//! Terminals: `pty.*`. Each is a program on a pseudo-terminal (ConPTY on
//! Windows). They outlive the window: reload it and they're still there, with
//! their recent output played back.
//!
//! Reading, writing and waiting for a program all block, so each terminal has
//! three threads:
//!
//! - *reader*: what the program prints goes to the windows,
//! - *writer*: what you type goes to the program, which may not be reading,
//! - *waiter*: sees the program end, and says so once its output is all read.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use serde_json::{Value, json};

use crate::parse::Parser;
use crate::rpc::{self, Answer, Windows, answer};
use crate::run::Utf8;

/// The methods a window can call here
pub const METHODS: &[&str] = &["pty.write", "pty.resize", "pty.close", "pty.stop", "pty.list"];

/// How much output a reloaded window gets back
const REPLAY: usize = 256 * 1024;
/// How far a program may get ahead of the slowest window. It's then held up,
/// as a real terminal would, so Ctrl+C works at once on `yes`.
const AHEAD: usize = 1024 * 1024;
/// A terminal whose program died sooner than this stays, so you can read why
const TOO_SOON: Duration = Duration::from_secs(2);
/// How long a program may ignore its terminal being closed
const PATIENCE: Duration = Duration::from_secs(2);

/// What a program's terminal says once the program has ended (see
/// `Builder::run_program`): the terminal itself waits for Enter
pub const EXITED: &str = "[exited with status ";

/// Windows' ConPTY starts by asking where the cursor is, and runs nothing until
/// it's told. The window may not have drawn the terminal yet, so the answer
/// comes from here, and the question is left out of the output: a reloaded
/// window would answer it again, into your shell.
const WHERE_IS_THE_CURSOR: &str = "\x1b[6n";
const CURSOR_IS_HERE: &str = "\x1b[1;1R";

#[cfg_attr(test, derive(serde::Deserialize), serde(rename_all = "camelCase"))]
pub struct Open {
    cwd: String,
    title: String,
    argv: Vec<String>,
    pub rows: f64,
    pub cols: f64,
    /// All of the environment
    pub env: BTreeMap<String, String>,
    /// Look for sanitizer reports and panics in what it prints
    pub watch: bool,
    pub want_tty: bool,
}

impl Open {
    pub fn new(cwd: &Path, title: String, argv: Vec<String>) -> Self {
        let env = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        Open { cwd: crate::paths::text(cwd), title, argv, rows: 24.0, cols: 80.0, env, watch: false, want_tty: false }
    }
}

#[derive(Serialize)]
pub struct Opened {
    id: String,
    title: String,
    cwd: String,
    /// The terminal's device, for the debugger: absent unless asked for
    #[serde(skip_serializing_if = "Option::is_none")]
    tty: Option<Value>,
}

struct Terminal {
    title: String,
    cwd: String,
    /// The end of what it printed
    output: String,
    started: Instant,
    alive: bool,
    code: Option<u32>,
    /// You closed the tab; the program may take a moment longer
    closed: bool,
    /// It's one of your programs, and that hasn't ended
    program: bool,
    /// None once the program has ended (or if it never started)
    running: Option<Running>,
}

struct Running {
    pty: Box<dyn MasterPty + Send>,
    input: mpsc::Sender<String>,
    pid: Option<u32>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// Nothing has the terminal open any more
    finished: Arc<AtomicBool>,
}

#[derive(Default)]
struct All {
    last_id: u64,
    open: BTreeMap<u64, Terminal>,
}

/// One lock for them all. It's also held while windows are told what happened:
/// a window that asks for the list then gets each piece of output exactly once,
/// either in the list or as an event after it.
pub struct Terminals {
    all: Mutex<All>,
    windows: Arc<Windows>,
}

impl Terminals {
    pub fn new(windows: Arc<Windows>) -> Arc<Self> {
        Arc::new(Terminals { all: Mutex::default(), windows })
    }

    fn lock(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap()
    }

    /// One of [`METHODS`]
    pub fn call(self: &Arc<Self>, method: &str, params: &str, reply: impl FnOnce(Answer)) {
        let p: Value = match serde_json::from_str(params) {
            Ok(p) => p,
            Err(e) => return reply(Err(format!("{method}: {e}"))),
        };
        let mut all = self.lock();
        // before the lock goes (see Terminals)
        reply(answer(match method {
            "pty.list" => all.list(),
            _ => {
                let id = rpc::id(&p["id"]);
                let terminal = id.and_then(|id| all.open.get_mut(&id)).filter(|t| !t.closed);
                json!(match (terminal, id) {
                    (Some(t), Some(id)) => match method {
                        "pty.write" => t.write(p["data"].as_str().unwrap_or("")),
                        "pty.resize" => t.resize(&p["rows"], &p["cols"]),
                        "pty.stop" => t.program && self.stop(id, t),
                        _ => {
                            t.closed = true;
                            if !t.hang_up() {
                                all.open.remove(&id);
                            }
                            self.windows.event("pty.closed", json!({ "id": id.to_string() }));
                            true
                        }
                    },
                    _ => false,
                })
            }
        }));
    }

    /// Starts a program (which takes a moment: not for an async task)
    pub fn open(self: &Arc<Self>, p: Open) -> Opened {
        let started = start(&p);
        let mut all = self.lock();
        all.last_id += 1;
        let id = all.last_id;
        self.windows.event("pty.opened", json!({ "id": id.to_string(), "title": p.title, "cwd": p.cwd, "program": p.watch }));
        let mut terminal =
            Terminal { title: p.title.clone(), cwd: p.cwd.clone(), output: String::new(), started: Instant::now(), alive: true, code: None, closed: false, program: p.watch, running: None };
        // null if it was asked for and there isn't one
        let mut tty = p.want_tty.then_some(Value::Null);
        #[cfg(unix)]
        if let (Some(tty), Ok(s)) = (&mut tty, &started) {
            *tty = json!(s.pty.tty_name());
        }
        #[cfg(windows)]
        let _ = &mut tty;
        let opened = Opened { id: id.to_string(), title: p.title.clone(), cwd: p.cwd.clone(), tty };
        match started {
            Ok(s) => {
                let (input, typed) = mpsc::channel();
                if cfg!(windows) {
                    let _ = input.send(CURSOR_IS_HERE.into());
                }
                let finished = Arc::new(AtomicBool::new(false));
                terminal.running = Some(Running { pty: s.pty, input, pid: s.child.process_id(), killer: s.child.clone_killer(), finished: finished.clone() });
                all.open.insert(id, terminal);
                drop(all);

                let watch = p.watch.then(|| Watch { parser: Parser::new(&p.cwd, None), title: p.title, partial: String::new(), reported: 0 });
                let watch = Arc::new(Mutex::new(watch));
                let progress = Arc::new(AtomicU64::new(0));
                let (closed, ended) = mpsc::channel();
                thread::spawn(move || write_all(s.writer, &typed));
                thread::spawn({
                    let (me, watch, progress) = (self.clone(), watch.clone(), progress.clone());
                    move || {
                        me.read_all(id, s.reader, &watch, &progress);
                        finished.store(true, Relaxed);
                        let _ = closed.send(());
                    }
                });
                let me = self.clone();
                thread::spawn(move || {
                    let code = wait(s.child);
                    me.drain(id, &ended, &progress);
                    me.ended(id, code);
                    if let Some(w) = watch.lock().unwrap().as_mut() {
                        w.last(&me.windows);
                    }
                });
            }
            Err(why) => {
                all.open.insert(id, terminal);
                self.printed(&mut all, id, &format!("{}: {why}\r\n", p.argv.first().map_or("", String::as_str)));
                drop(all);
                self.ended(id, 127);
            }
        }
        opened
    }

    /// A terminal for a program that something else starts (the debugger does):
    /// its id, and its device
    pub fn open_for_program(self: &Arc<Self>, title: String, env: BTreeMap<String, String>) -> (String, Option<String>) {
        let script = r#"printf "(The program you are debugging reads and writes here.)\n"; exec sleep 2147483647"#;
        let argv = ["/bin/sh", "-c", script].map(String::from).to_vec();
        let o = self.open(Open { env, want_tty: true, ..Open::new(&crate::paths::home(), title, argv) });
        (o.id, o.tty.and_then(|t| t.as_str().map(String::from)))
    }

    fn printed(&self, all: &mut All, id: u64, text: &str) {
        let Some(t) = all.open.get_mut(&id) else { return };
        t.output += text;
        // cut now and then, not for every line
        if t.output.len() > 2 * REPLAY {
            t.output = tail(&t.output).to_string();
        }
        self.windows.event_as_is("pty.data", json!({ "id": id.to_string(), "data": text }));
    }

    fn read_all(&self, id: u64, mut from: Box<dyn Read + Send>, watch: &Mutex<Option<Watch>>, progress: &AtomicU64) {
        let mut buf = vec![0; 64 * 1024];
        let mut utf8 = Utf8::default();
        let mut asked = !cfg!(windows);
        loop {
            let n = from.read(&mut buf).unwrap_or(0);
            let mut text = utf8.text(&buf[..n]);
            if !asked && text.contains(WHERE_IS_THE_CURSOR) {
                text = text.replacen(WHERE_IS_THE_CURSOR, "", 1);
                asked = true;
            }
            if !text.is_empty() {
                self.printed(&mut self.lock(), id, &text);
                let over = watch.lock().unwrap().as_mut().is_some_and(|w| {
                    w.printed(&text, &self.windows);
                    w.partial.contains(EXITED)
                });
                if over {
                    self.program_over(id);
                }
            }
            progress.fetch_add(1, Relaxed);
            if n == 0 {
                return;
            }
            while self.windows.behind() > AHEAD {
                thread::sleep(Duration::from_millis(2));
                progress.fetch_add(1, Relaxed);
            }
        }
    }

    /// Your program has ended; its terminal stays until you've read it
    fn program_over(&self, id: u64) {
        if let Some(t) = self.lock().open.get_mut(&id)
            && std::mem::replace(&mut t.program, false)
        {
            self.windows.event("pty.over", json!({ "id": id.to_string() }));
        }
    }

    /// Ctrl+C, as if you had typed it. A program that takes no notice is ended.
    fn stop(self: &Arc<Self>, id: u64, t: &Terminal) -> bool {
        let me = self.clone();
        thread::spawn(move || {
            thread::sleep(PATIENCE);
            if let Some(t) = me.lock().open.get_mut(&id).filter(|t| t.program) {
                t.end_program();
            }
        });
        t.write("\x03")
    }

    /// The program has ended; wait for the last of its output. Not for ever: a
    /// background job may keep the terminal open for as long as it likes.
    fn drain(&self, id: u64, ended: &mpsc::Receiver<()>, progress: &AtomicU64) {
        // Windows keeps the output open until we let go of the terminal
        #[cfg(windows)]
        let _pty = self.lock().open.get_mut(&id).and_then(|t| t.running.take()).map(|r| r.pty);
        #[cfg(windows)]
        drop(_pty);
        let _ = id;
        let mut before = progress.load(Relaxed);
        while let Err(RecvTimeoutError::Timeout) = ended.recv_timeout(Duration::from_millis(500)) {
            let now = progress.load(Relaxed);
            if now == before {
                return;
            }
            before = now;
        }
    }

    fn ended(&self, id: u64, code: u32) {
        let mut all = self.lock();
        let Some(t) = all.open.get_mut(&id) else { return };
        t.alive = false;
        t.code = Some(code);
        t.running = None;
        let (closed, stays) = (t.closed, t.started.elapsed() <= TOO_SOON);
        self.windows.event("pty.exit", json!({ "id": id.to_string(), "code": code }));
        // You typed exit (or pressed Enter after a program ran): the tab goes
        if closed || !stays {
            all.open.remove(&id);
        }
        if !closed && !stays {
            self.windows.event("pty.closed", json!({ "id": id.to_string() }));
        }
    }

    /// The app is closing
    pub fn stop_all(&self) {
        for t in self.lock().open.values_mut() {
            t.hang_up();
        }
    }
}

impl All {
    fn list(&self) -> Value {
        let one = |(id, t): (&u64, &Terminal)| {
            json!({ "id": id.to_string(), "title": t.title, "cwd": t.cwd, "alive": t.alive, "code": t.code, "program": t.program && t.alive, "replay": tail(&t.output) })
        };
        self.open.iter().filter(|(_, t)| !t.closed).map(one).collect()
    }
}

/// The last [`REPLAY`] bytes, or a little less so as not to cut a character
fn tail(s: &str) -> &str {
    let mut from = s.len().saturating_sub(REPLAY);
    while !s.is_char_boundary(from) {
        from += 1;
    }
    &s[from..]
}

impl Terminal {
    fn write(&self, data: &str) -> bool {
        self.running.as_ref().is_some_and(|r| r.input.send(data.into()).is_ok())
    }

    fn resize(&self, rows: &Value, cols: &Value) -> bool {
        let Some(r) = &self.running else { return false };
        let n = |v: &Value| v.as_f64().unwrap_or(0.0);
        let _ = r.pty.resize(size(n(rows), n(cols)));
        true
    }

    /// End what the terminal's shell is running, not the shell, which then says
    /// how it ended. Where that can't be done, all of it goes.
    fn end_program(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.running.as_ref().and_then(|r| r.pid)
            && std::process::Command::new("pkill").args(["-KILL", "-P", &pid.to_string()]).status().is_ok_and(|s| s.success())
        {
            return;
        }
        self.hang_up();
    }

    /// Hang up on the shell and on whatever is running in the foreground (make,
    /// vim, a program you ran), like closing a terminal window. False if there
    /// was nothing to hang up on.
    fn hang_up(&mut self) -> bool {
        let Some(r) = &mut self.running else { return false };
        #[cfg(unix)]
        {
            use rustix::process::{Pid, Signal, kill_process_group};
            // The shell leads a session of its own, so its number is its group's too
            let groups = [r.pid.map(|p| p as i32), r.pty.process_group_leader()];
            let groups: Vec<Pid> = groups.into_iter().flatten().filter(|p| *p > 1).filter_map(Pid::from_raw).collect();
            for g in &groups {
                let _ = kill_process_group(*g, Signal::HUP);
            }
            let finished = r.finished.clone();
            thread::spawn(move || {
                thread::sleep(PATIENCE);
                for g in groups.iter().filter(|_| !finished.load(Relaxed)) {
                    let _ = kill_process_group(*g, Signal::KILL); // it ignored the hang-up
                }
            });
        }
        #[cfg(not(unix))]
        let _ = (PATIENCE, r.pid, r.finished.load(Relaxed));
        #[cfg(not(unix))]
        let _ = r.killer.kill();
        #[cfg(unix)]
        let _ = &r.killer;
        true
    }
}

// ---- the program ------------------------------------------------------------

struct Started {
    pty: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
}

fn size(rows: f64, cols: f64) -> PtySize {
    let n = |v: f64| v.clamp(1.0, 1000.0) as u16;
    PtySize { rows: n(rows), cols: n(cols), pixel_width: 0, pixel_height: 0 }
}

fn start(p: &Open) -> Result<Started, String> {
    let mut cmd = CommandBuilder::from_argv(p.argv.iter().map(Into::into).collect());
    cmd.cwd(&p.cwd); // your home folder if it isn't there
    cmd.env_clear();
    for (k, v) in &p.env {
        cmd.env(k, v);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let go = || {
        let pair = native_pty_system().openpty(size(p.rows, p.cols))?;
        let child = pair.slave.spawn_command(cmd)?;
        // pair.slave goes here: while we had it open too, its end would never come
        let (reader, writer) = (pair.master.try_clone_reader()?, pair.master.take_writer()?);
        anyhow_ok(Started { pty: pair.master, child, reader, writer })
    };
    go().map_err(|e| why_not(&e.to_string()))
}

/// portable-pty lists every folder it looked in: say what a shell would
fn why_not(error: &str) -> String {
    if error.contains("not executable") || error.contains("is a directory") {
        "Permission denied".into()
    } else if ["No viable candidates", "not exist", "n't exist"].iter().any(|s| error.contains(s)) {
        "No such file or directory".into()
    } else {
        error.replace('\n', "\r\n")
    }
}

/// Says which error type `?` turns the others into, in the closure above
fn anyhow_ok<T>(value: T) -> Result<T, Box<dyn std::error::Error>> {
    Ok(value)
}

fn write_all(mut to: Box<dyn Write + Send>, typed: &mpsc::Receiver<String>) {
    for text in typed {
        if to.write_all(text.as_bytes()).and_then(|()| to.flush()).is_err() {
            return;
        }
    }
}

/// Its exit code; for a signal, 128 + the signal's number, as a shell counts
fn wait(child: Box<dyn Child + Send + Sync>) -> u32 {
    let mut child: Box<dyn Child> = child;
    #[cfg(unix)]
    if let Some(c) = child.downcast_mut::<std::process::Child>() {
        use std::os::unix::process::ExitStatusExt;
        return c.wait().map_or(1, |s| s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)) as u32);
    }
    child.wait().map_or(1, |s| s.exit_code())
}

// ---- problems in what it prints ---------------------------------------------

/// A sanitizer's report, or a Rust panic, becomes a problem that points at the
/// line in your code
struct Watch {
    parser: Parser,
    title: String,
    /// The last line, until its end comes
    partial: String,
    reported: usize,
}

impl Watch {
    fn printed(&mut self, text: &str, windows: &Windows) {
        self.partial += text;
        if let Some(end) = self.partial.rfind('\n') {
            let rest = self.partial.split_off(end + 1);
            for line in self.partial[..end].split('\n') {
                self.parser.line(line);
            }
            self.partial = rest;
        }
        const WORTH_A_LOOK: [&str; 5] = ["ABORTING", "runtime error", "SUMMARY: ", "RUST_BACKTRACE", "panicked at"];
        if WORTH_A_LOOK.iter().any(|w| text.contains(w)) {
            self.report(windows);
        }
    }

    fn last(&mut self, windows: &Windows) {
        self.parser.line(&std::mem::take(&mut self.partial));
        self.report(windows);
    }

    fn report(&mut self, windows: &Windows) {
        let problems = self.parser.problems();
        if problems.len() > self.reported {
            self.reported = problems.len();
            windows.event("build.runtime", json!({ "title": self.title, "problems": problems }));
        }
    }
}

#[cfg(all(test, unix))]
#[path = "terminal_tests.rs"]
mod tests;
