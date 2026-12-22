//! Running programs: every compiler, build tool, test program and judge case.
//!
//! [`Runs::stream`] shows the output as it comes and reads the problems in it;
//! [`Runs::capture`] keeps stdout and stderr apart. Both are [`execute`]
//! underneath, which starts a program and sees it to its end: feeding it its
//! input, reading both its outputs, and watching the clock, all at once.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::sleep;

use crate::parse::{Parser, Problem};
use crate::paths;
use crate::rpc::{self, Answer, Windows, answer};
use crate::system::install_hint;

const MB: usize = 1024 * 1024;
/// More output than this is neither shown nor kept
const MAX_TEXT: usize = 4 * MB;
/// After asking a program to stop: how long it has
const PATIENCE: Duration = Duration::from_secs(2);
/// After stopping a program: how long its output may stay open
const LINGER: Duration = Duration::from_secs(2);

/// This program's own environment
pub fn whole_env() -> BTreeMap<String, String> {
    std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
}

/// What to run. `env` is all of it.
#[cfg_attr(test, derive(serde::Deserialize), serde(rename_all = "camelCase"))]
struct Program {
    cmd: String,
    args: Vec<String>,
    cwd: String,
    env: HashMap<String, String>,
    input: Option<String>,
    timeout_ms: Option<f64>,
    /// Told its process number once it runs
    #[cfg_attr(test, serde(skip))]
    started: Option<Box<dyn FnOnce(u32) + Send>>,
}

impl Program {
    fn new(cmd: &str, args: Vec<String>, cwd: &Path) -> Self {
        let env = whole_env().into_iter().collect();
        Program { cmd: cmd.into(), args, cwd: paths::text(cwd), env, input: None, timeout_ms: None, started: None }
    }
}

/// `Stream::new("make", args, folder).title("make").quiet()`: a program to run,
/// and how
impl Stream {
    pub fn new(cmd: &str, args: Vec<String>, cwd: &Path) -> Self {
        let mut program = Program::new(cmd, args, cwd);
        program.env.insert("LC_ALL".into(), "C".into()); // messages in English, for the parser
        let tool = paths::name(Path::new(cmd));
        let hint = if tool == "owcc" { "bash scripts/install-open-watcom.sh, note 0.4".into() } else { install_hint(&tool) };
        Stream { program, title: None, source: None, quiet: false, lines: false, hint: Some(hint) }
    }
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
    pub fn source(mut self, source: &str) -> Self {
        self.source = Some(source.into());
        self
    }
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
    pub fn lines(mut self) -> Self {
        self.lines = true;
        self
    }
    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.program.env.insert(name.into(), value.into());
        self
    }
    pub fn input(mut self, input: String) -> Self {
        self.program.input = Some(input);
        self
    }
    /// Stop it after this many milliseconds
    pub fn limit(mut self, ms: f64) -> Self {
        self.program.timeout_ms = Some(ms);
        self
    }
    /// Call this with its process number once it runs
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn on_start(mut self, f: impl FnOnce(u32) + Send + 'static) -> Self {
        self.program.started = Some(Box::new(f));
        self
    }
}

impl Capture {
    pub fn new(cmd: &str, args: Vec<String>, cwd: &Path) -> Self {
        Capture { program: Program::new(cmd, args, cwd), max_out: 8 * MB, max_err: 8 * MB, stop_when_full: false }
    }
    pub fn input(mut self, input: String) -> Self {
        self.program.input = Some(input);
        self
    }
    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.program.env.insert(name.into(), value.into());
        self
    }
    /// Stop it after this many milliseconds
    pub fn limit(mut self, ms: f64) -> Self {
        self.program.timeout_ms = Some(ms);
        self
    }
    /// Stop it when it has printed more than is kept
    pub fn stop_when_full(mut self) -> Self {
        self.stop_when_full = true;
        self
    }
    /// How many bytes of output to keep
    pub fn keep(mut self, bytes: usize) -> Self {
        self.max_out = bytes;
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    /// Ask it to stop
    Term,
    /// Don't ask
    Kill,
}

/// What happens while a program runs
enum Event {
    Out(String),
    Err(String),
    TimedOut,
}

struct Ended {
    /// None: a signal ended it
    code: Option<u32>,
    signal: Option<i32>,
    timed_out: bool,
    /// By you
    stopped: bool,
    ms: f64,
}

/// The programs running now, so that they can be stopped
#[derive(Default)]
pub struct Runs {
    next: AtomicU64,
    /// With its title, if it's shown in the Build panel
    going: Mutex<HashMap<u64, Going>>,
}

/// How to stop it, and its title
type Going = (UnboundedSender<Stop>, Option<String>);

/// Takes a program off the list when it goes out of scope, however that happens
struct Listed<'a> {
    runs: &'a Runs,
    id: u64,
    stop: UnboundedSender<Stop>,
    stopped: UnboundedReceiver<Stop>,
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        self.runs.going.lock().unwrap().remove(&self.id);
    }
}

impl Runs {
    fn list(&self, title: Option<String>) -> Listed<'_> {
        let (stop, stopped) = unbounded_channel();
        let id = self.next.fetch_add(1, Relaxed) + 1;
        self.going.lock().unwrap().insert(id, (stop.clone(), title));
        Listed { runs: self, id, stop, stopped }
    }

    /// `build.running`: what the Stop button would stop
    pub fn running(&self) -> Answer {
        let going = self.going.lock().unwrap();
        answer(going.iter().filter_map(|(id, (_, title))| Some(json!({ "runId": id.to_string(), "title": title.as_ref()? }))).collect::<Vec<_>>())
    }

    /// `build.cancel`: whether there was anything to stop. Without a runId:
    /// everything that's shown.
    pub fn cancel(&self, params: &str) -> Answer {
        let v: Value = serde_json::from_str(params).map_err(|e| format!("build.cancel: {e}"))?;
        let going = self.going.lock().unwrap();
        if v["runId"].is_null() {
            let shown = going.values().filter(|(_, title)| title.is_some());
            return answer(shown.filter(|(stop, _)| stop.send(Stop::Term).is_ok()).count() > 0);
        }
        answer(rpc::id(&v["runId"]).and_then(|id| going.get(&id)).is_some_and(|(stop, _)| stop.send(Stop::Term).is_ok()))
    }

    /// The app is closing: nothing it started stays behind
    pub async fn stop_all(&self) {
        for (stop, _) in self.going.lock().unwrap().values() {
            let _ = stop.send(Stop::Kill);
        }
        let until = Instant::now() + LINGER;
        while !self.going.lock().unwrap().is_empty() && Instant::now() < until {
            sleep(Duration::from_millis(20)).await;
        }
    }
}

// ---- a program from start to end --------------------------------------------

async fn execute(p: Program, listed: &mut Listed<'_>, mut on: impl FnMut(Event)) -> io::Result<Ended> {
    let started = Instant::now();
    let mut cmd = Command::new(&p.cmd);
    cmd.args(&p.args).current_dir(&p.cwd).env_clear().envs(&p.env);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // Its own process group, so that a time limit also ends what it started
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // no console window
    let mut child = cmd.spawn()?;
    let pid = child.id();
    if let (Some(started), Some(pid)) = (p.started, pid) {
        started(pid);
    }

    // A task of its own: a program that writes a lot before it reads would
    // otherwise wait for us while we wait for it
    let mut stdin = child.stdin.take().expect("piped above");
    let input = p.input.unwrap_or_default();
    tokio::spawn(async move {
        let _ = stdin.write_all(input.as_bytes()).await; // it may not read it all
    }); // dropped here: end of input

    let mut out = Pipe::new(child.stdout.take().expect("piped above"));
    let mut err = Pipe::new(child.stderr.take().expect("piped above"));
    let limit = p.timeout_ms.filter(|t| *t > 0.0).map(|t| Duration::from_secs_f64(t / 1000.0));
    let mut timed_out = false;
    let mut status: Option<ExitStatus> = None;
    let mut give_up: Option<Instant> = None;
    let mut asked: Option<Instant> = None;

    // Over when it has ended *and* both outputs are closed
    while status.is_none() || out.open || err.open {
        let mut stop = None;
        // In this order, not a random one. Stopping comes before output, which
        // may never end; and what was printed to stdout before stderr stays so.
        tokio::select! {
            biased;
            s = listed.stopped.recv() => stop = s,
            () = sleep(limit.unwrap_or_default().saturating_sub(started.elapsed())), if limit.is_some() && !timed_out => {
                timed_out = true;
                on(Event::TimedOut);
                stop = Some(Stop::Kill);
            }
            // It was asked to stop, and hasn't
            () = sleep(asked.map_or(PATIENCE, |t| t.saturating_duration_since(Instant::now()))), if asked.is_some() && give_up.is_none() => stop = Some(Stop::Kill),
            // Something it started has left the group and kept its output open
            () = sleep(give_up.map_or(LINGER, |t| t.saturating_duration_since(Instant::now()))), if give_up.is_some() => break,
            text = out.read(), if out.open => on(Event::Out(text)),
            text = err.read(), if err.open => on(Event::Err(text)),
            s = child.wait(), if status.is_none() => status = Some(s?),
        }
        if let Some(how) = stop {
            signal(&mut child, pid, how);
            if how == Stop::Kill {
                give_up.get_or_insert(Instant::now() + LINGER);
            } else {
                asked.get_or_insert(Instant::now() + PATIENCE);
            }
        }
    }
    let (code, signal) = ending(status);
    Ok(Ended { code, signal, timed_out, stopped: asked.is_some(), ms: started.elapsed().as_secs_f64() * 1000.0 })
}

#[cfg(unix)]
fn signal(_: &mut Child, pid: Option<u32>, how: Stop) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let signal = if how == Stop::Term { Signal::TERM } else { Signal::KILL };
    if let Some(group) = pid.and_then(|p| Pid::from_raw(p as i32)) {
        let _ = kill_process_group(group, signal); // an error: already gone
    }
}
#[cfg(windows)]
fn signal(child: &mut Child, pid: Option<u32>, _: Stop) {
    // what it started too: stopping ninja alone would leave its compilers going
    if let Some(pid) = pid {
        let mut kill = std::process::Command::new("taskkill");
        std::os::windows::process::CommandExt::creation_flags(&mut kill, 0x0800_0000);
        let _ = kill.args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.start_kill();
}

fn ending(status: Option<ExitStatus>) -> (Option<u32>, Option<i32>) {
    #[cfg(unix)]
    let signal = status.and_then(|s| std::os::unix::process::ExitStatusExt::signal(&s));
    #[cfg(not(unix))]
    let signal = None;
    // u32: a crash on Windows is 0xC0000005, not a negative number
    (status.and_then(|s| s.code()).map(|c| c as u32), signal)
}

/// One of a program's outputs, as text
struct Pipe<R> {
    from: R,
    open: bool,
    /// On the heap: an async function's variables are part of its future, and
    /// futures get moved around on the stack
    buf: Box<[u8]>,
    text: Utf8,
}

impl<R: AsyncRead + Unpin> Pipe<R> {
    fn new(from: R) -> Self {
        Pipe { from, open: true, buf: vec![0; 64 * 1024].into(), text: Utf8::default() }
    }

    /// The next piece. (Safe in `select!`: nothing is lost if another branch
    /// finishes first, because the read is the only thing that waits.)
    async fn read(&mut self) -> String {
        let n = self.from.read(&mut self.buf).await.unwrap_or(0);
        self.open = n > 0;
        self.text.text(&self.buf[..n])
    }
}

/// Bytes into text, a piece at a time
#[derive(Default)]
pub struct Utf8 {
    /// The start of a character whose other bytes haven't come yet
    cut: Vec<u8>,
}

impl Utf8 {
    /// No bytes: that was the end, so give up on the rest of the character
    pub fn text(&mut self, bytes: &[u8]) -> String {
        self.cut.extend_from_slice(bytes);
        let whole = if bytes.is_empty() { self.cut.len() } else { self.cut.len() - unfinished(&self.cut) };
        let rest = self.cut.split_off(whole);
        let text = String::from_utf8_lossy(&self.cut).into_owned();
        self.cut = rest;
        text
    }
}

/// How many bytes at the end are the start of a UTF-8 character that goes on
fn unfinished(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let needs = match bytes[bytes.len() - back] {
            0x80..=0xBF => continue, // the middle of one: look further back
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        return if needs > back { back } else { 0 };
    }
    0
}

// ---- output to the Build panel ----------------------------------------------

#[cfg_attr(test, derive(serde::Deserialize), serde(rename_all = "camelCase"))]
pub struct Stream {
    #[cfg_attr(test, serde(flatten))]
    program: Program,
    title: Option<String>,
    /// What to call the compiler in the Problems list
    source: Option<String>,
    /// Don't show it in the Build panel
    quiet: bool,
    /// Whoever asked wants each line as it comes
    lines: bool,
    /// How to install it, if it turns out not to be
    hint: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Streamed {
    run_id: String,
    pub code: u32,
    pub problems: Vec<Problem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// You pressed Stop
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// It was over its limit
    #[serde(skip)]
    pub timed_out: bool,
    /// For whoever asked: the windows have had it already
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

/// Where a program's output goes
struct Panel<'a, F: Fn(&[String])> {
    id: String,
    windows: Option<&'a Windows>,
    lines: Option<F>,
    parser: Parser,
    /// The last line of each output, until its end comes. Two of them: a tool
    /// that writes to both would have lines with another in the middle.
    partial: [String; 2],
    output: String,
    full: bool,
}

impl<F: Fn(&[String])> Panel<'_, F> {
    fn show(&mut self, text: &str) {
        self.output += text;
        if let Some(w) = self.windows {
            w.event("build.output", json!({ "runId": self.id, "text": text }));
        }
    }

    /// `from`: 0 for its output, 1 for its errors
    fn text(&mut self, from: usize, text: &str) {
        if self.output.len() < MAX_TEXT {
            self.show(text);
        } else if !std::mem::replace(&mut self.full, true) {
            self.show("\n[a lot of output: the rest isn't shown]\n");
        }
        let partial = &mut self.partial[from];
        *partial += text;
        // no newline in a megabyte: that isn't a line anyone needs whole
        if let Some(end) = partial.rfind('\n').or_else(|| (partial.len() > MB).then_some(partial.len())) {
            let rest = partial.get(end + 1..).unwrap_or("").to_string();
            partial.truncate(end);
            let whole = std::mem::replace(partial, rest);
            self.whole_lines(&whole);
        }
    }

    fn whole_lines(&mut self, text: &str) {
        for line in text.split('\n') {
            self.parser.line(line);
        }
        if let Some(lines) = &self.lines {
            lines(&text.split('\n').map(String::from).collect::<Vec<_>>());
        }
    }
}

impl Runs {
    /// `part` gets the lines as they come, if they were asked for
    pub async fn stream(&self, p: Stream, windows: &Windows, part: impl Fn(&[String])) -> Streamed {
        let mut listed = self.list((!p.quiet).then(|| p.title.clone().unwrap_or_else(|| p.program.cmd.clone())));
        let Stream { program, title, source, quiet, lines, hint } = p;
        let mut panel = Panel {
            id: listed.id.to_string(),
            windows: (!quiet).then_some(windows),
            lines: lines.then_some(part),
            parser: Parser::new(&program.cwd, source),
            partial: Default::default(),
            output: String::new(),
            full: false,
        };
        let cmd = program.cmd.clone();
        let seconds = program.timeout_ms.unwrap_or_default() / 1000.0;
        if !quiet {
            let command = [std::slice::from_ref(&cmd), &program.args].concat().join(" ");
            windows.event("build.start", json!({ "runId": panel.id, "title": title, "command": command, "cwd": program.cwd }));
        }

        let ended = execute(program, &mut listed, |event| match event {
            Event::Out(t) | Event::Err(t) if t.is_empty() => {}
            Event::Out(t) => panel.text(0, &t),
            Event::Err(t) => panel.text(1, &t),
            Event::TimedOut => panel.show(&format!("\n[stopped after {} s: an endless loop?]\n", seconds.round())),
        })
        .await;

        let stopped = ended.as_ref().is_ok_and(|e| e.stopped);
        let timed_out = ended.as_ref().is_ok_and(|e| e.timed_out);
        if stopped {
            panel.show("\n[stopped]\n");
        }
        let code = match ended {
            // it may have had time to end well, but it isn't what you asked for
            Ok(e) if e.stopped && e.code == Some(0) => 143,
            // as a shell counts: 128 + the signal that ended it
            Ok(e) => e.code.unwrap_or_else(|| 128 + e.signal.unwrap_or(9) as u32),
            Err(e) => {
                let why = match e.kind() {
                    io::ErrorKind::NotFound => format!("not installed ({})", hint.unwrap_or_default()),
                    _ => paths::not_started(&cmd, &e),
                };
                panel.show(&format!("\n{cmd}: {why}\n"));
                127
            }
        };
        for last in std::mem::take(&mut panel.partial) {
            if !last.is_empty() {
                panel.whole_lines(&last);
            }
        }
        let mut done = Streamed { run_id: panel.id, code, problems: panel.parser.problems().to_vec(), title, stopped, timed_out, output: None };
        if !quiet {
            windows.event("build.done", &done);
        }
        done.output = Some(panel.output);
        done
    }
}

// ---- output kept, not shown -------------------------------------------------

#[cfg_attr(test, derive(serde::Deserialize), serde(rename_all = "camelCase"))]
pub struct Capture {
    #[cfg_attr(test, serde(flatten))]
    program: Program,
    /// Output past these is dropped...
    max_out: usize,
    max_err: usize,
    /// ...or past `max_out`, the program is stopped
    stop_when_full: bool,
}

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Captured {
    pub code: Option<u32>,
    pub signal: Option<i32>,
    pub out: String,
    pub err: String,
    pub ms: f64,
    pub timed_out: bool,
    pub too_much: bool,
    /// It couldn't be started
    pub error: Option<String>,
}

impl Runs {
    pub async fn capture(&self, p: Capture) -> Captured {
        /// Add what there's room for; false if that wasn't everything
        fn keep(all: &mut String, text: &str, max: usize) -> bool {
            let mut room = text.len().min(max - all.len().min(max));
            while !text.is_char_boundary(room) {
                room -= 1;
            }
            all.push_str(&text[..room]);
            room == text.len()
        }
        let mut listed = self.list(None);
        let stop = listed.stop.clone();
        let cmd = p.program.cmd.clone();
        let mut c = Captured::default();
        let ended = execute(p.program, &mut listed, |event| match event {
            Event::Out(t) => {
                if !keep(&mut c.out, &t, p.max_out) && !std::mem::replace(&mut c.too_much, true) && p.stop_when_full {
                    let _ = stop.send(Stop::Kill);
                }
            }
            Event::Err(t) => {
                keep(&mut c.err, &t, p.max_err);
            }
            Event::TimedOut => {}
        })
        .await;
        match ended {
            Ok(e) => Captured { code: e.code, signal: e.signal, ms: e.ms, timed_out: e.timed_out, ..c },
            Err(e) => Captured { code: Some(127), error: Some(paths::not_started(&cmd, &e)), ..c },
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
