//! Talking to gdb, through its machine interface (MI): numbered commands, and
//! answers and news a line at a time.
//!
//! ```text
//! 7-stack-list-frames                               we ask
//! 7^done,stack=[frame={level="0",func="main"}]      the answer to 7
//! *stopped,reason="breakpoint-hit",...              news
//! ~"Breakpoint 1, main () at a.c:5\n"               what it would say to a person
//! ```

use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(15);
/// How long gdb gets to end the program, and itself
const LAST_WORDS: Duration = Duration::from_millis(500);
const GONE: &str = "gdb stopped";

/// What gdb says without being asked
#[derive(Debug, PartialEq)]
pub enum News {
    /// A command has set the program going. Told before the command's own
    /// answer, so whoever sent it can't see the program as still paused.
    Going,
    /// `*stopped`, `*running`, `=library-loaded`...
    Record(String, Value),
    /// gdb's own words
    Console(String),
    /// What the program printed, when it has no terminal of its own
    Program(String),
    Exited,
}

/// Commands waiting for their answer. None once gdb has gone.
type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>>;

enum Say {
    Line(String),
    Quit,
}

pub struct Gdb {
    say: UnboundedSender<Say>,
    waiting: Waiting,
    next: Mutex<u64>,
}

impl Gdb {
    /// `env` is all of the environment (see `run::Program`)
    pub fn start(program: &str, cwd: &str, env: &BTreeMap<String, String>, news: impl Fn(News) + Send + Sync + 'static) -> Result<Gdb, String> {
        let mut cmd = Command::new(program);
        cmd.args(["--interpreter=mi2", "-q", "-nx"]).current_dir(cwd).env_clear().envs(env);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // no console window
        let mut child = cmd.spawn().map_err(|e| format!("couldn't run {program} ({e}). Is it installed?"))?;
        let stdin = child.stdin.take().expect("piped above");
        let mut out = BufReader::new(child.stdout.take().expect("piped above"));
        let mut err = child.stderr.take().expect("piped above");

        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let news = Arc::new(news);
        let (say, said) = unbounded_channel();
        tokio::spawn({
            let (waiting, news) = (waiting.clone(), news.clone());
            async move {
                let mut line = Vec::new();
                while out.read_until(b'\n', &mut line).await.is_ok_and(|n| n > 0) {
                    heard(line.trim_ascii_end(), &waiting, &*news);
                    line.clear();
                }
            }
        });
        tokio::spawn({
            let news = news.clone();
            async move {
                let mut buf = vec![0; 4096];
                while let Ok(n @ 1..) = err.read(&mut buf).await {
                    news(News::Console(String::from_utf8_lossy(&buf[..n]).into_owned()));
                }
            }
        });
        tokio::spawn({
            let waiting = waiting.clone();
            async move {
                see_out(child, stdin, said).await;
                // whoever is still waiting: dropping their sender tells them
                waiting.lock().unwrap().take();
                news(News::Exited);
            }
        });
        Ok(Gdb { say, waiting, next: Mutex::new(1) })
    }

    /// One command and its answer
    pub async fn ask(&self, command: &str) -> Result<Value, String> {
        let (tx, rx) = oneshot::channel();
        let number = {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            *next
        };
        self.waiting.lock().unwrap().as_mut().ok_or(GONE)?.insert(number, tx);
        // a newline would make two commands of it
        let _ = self.say.send(Say::Line(format!("{number}{}\n", command.replace(['\n', '\r'], " "))));
        match timeout(PATIENCE, rx).await {
            Ok(answer) => answer.unwrap_or(Err(GONE.into())),
            Err(_) => {
                if let Some(w) = self.waiting.lock().unwrap().as_mut() {
                    w.remove(&number);
                }
                Err(format!("gdb didn't answer: {command}"))
            }
        }
    }

    /// End the program and gdb
    pub fn quit(&self) {
        let _ = self.say.send(Say::Quit);
    }

    /// Until it has
    pub async fn gone(&self) {
        self.say.closed().await;
    }
}

/// Passes on what we say until gdb ends, by itself or because it was told to
async fn see_out(mut child: Child, mut stdin: ChildStdin, mut said: UnboundedReceiver<Say>) {
    loop {
        tokio::select! {
            _ = child.wait() => return,
            say = said.recv() => match say {
                Some(Say::Line(l)) => { let _ = stdin.write_all(l.as_bytes()).await; }
                Some(Say::Quit) | None => break,
            },
        }
    }
    let _ = stdin.write_all(b"-gdb-exit\n").await;
    if timeout(LAST_WORDS, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

fn heard(line: &[u8], waiting: &Waiting, news: &impl Fn(News)) {
    let digits = line.iter().take_while(|b| b.is_ascii_digit()).count();
    let number = std::str::from_utf8(&line[..digits]).ok().and_then(|n| n.parse::<u64>().ok());
    let line_text = || format!("{}\n", String::from_utf8_lossy(line));
    let Some((kind, rest)) = line[digits..].split_first() else {
        if digits > 0 {
            news(News::Program(line_text()));
        }
        return;
    };
    let word = rest.iter().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')).count();
    let (word, after) = rest.split_at(word);
    let word = String::from_utf8_lossy(word);
    let body = || fields(after.strip_prefix(b",").unwrap_or_default());
    match (kind, number) {
        (b'^', Some(number)) => {
            if word == "running" {
                news(News::Going);
            }
            let asker = waiting.lock().unwrap().as_mut().and_then(|w| w.remove(&number));
            if let Some(asker) = asker {
                let body = body();
                let _ = asker.send(if word == "error" { Err(body["msg"].as_str().unwrap_or("gdb error").into()) } else { Ok(body) });
            }
        }
        (b'^', None) => {}
        (b'*' | b'=', None) if !word.is_empty() => news(News::Record(word.into_owned(), body())),
        (b'~' | b'&', None) if rest.starts_with(b"\"") => news(News::Console(Mi { text: rest, at: 0 }.string())),
        (b'@', None) if rest.starts_with(b"\"") => news(News::Program(Mi { text: rest, at: 0 }.string())),
        _ if line.starts_with(b"(gdb)") => {}
        _ => news(News::Program(line_text())),
    }
}

/// `a="1",b={c="2"},d=["3","4"]` as JSON. In a list of `name=value`, the names
/// are all the same (`stack=[frame={},frame={}]`), so they're left out.
fn fields(text: &[u8]) -> Value {
    let mut mi = Mi { text, at: 0 };
    let mut out = Map::new();
    while let Some(name) = mi.name() {
        let value = mi.value();
        out.insert(name, value);
        mi.skip(b',');
    }
    out.into()
}

struct Mi<'a> {
    text: &'a [u8],
    at: usize,
}

impl Mi<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn skip(&mut self, b: u8) {
        if self.peek() == Some(b) {
            self.at += 1;
        }
    }

    /// `name=`, if that's what comes next
    fn name(&mut self) -> Option<String> {
        let rest = &self.text[self.at.min(self.text.len())..];
        let n = rest.iter().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')).count();
        if n == 0 || rest.get(n) != Some(&b'=') {
            return None;
        }
        self.at += n + 1;
        Some(String::from_utf8_lossy(&rest[..n]).into_owned())
    }

    fn value(&mut self) -> Value {
        match self.peek() {
            Some(b'"') => self.string().into(),
            Some(b'{') => {
                let mut out = Map::new();
                self.inside(b'}', |name, value| {
                    out.insert(name.unwrap_or_default(), value);
                });
                out.into()
            }
            Some(b'[') => {
                let mut out = Vec::new();
                self.inside(b']', |_, value| out.push(value));
                out.into()
            }
            _ => Value::Null,
        }
    }

    fn inside(&mut self, close: u8, mut each: impl FnMut(Option<String>, Value)) {
        self.at += 1;
        while self.peek().is_some_and(|b| b != close) {
            let before = self.at;
            let name = self.name();
            let value = self.value();
            each(name, value);
            self.skip(b',');
            if self.at == before {
                self.at = self.text.len(); // not MI: give up instead of going round for ever
            }
        }
        self.at += 1;
    }

    /// gdb writes some bytes of é or Ж as they are and some as `\237`, so
    /// they're put back together as bytes before being read as text
    fn string(&mut self) -> String {
        let mut out = Vec::new();
        self.at += 1;
        while let Some(b) = self.peek() {
            self.at += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(c) = self.peek() else { break };
                    self.at += 1;
                    match c {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'0'..=b'7' => {
                            let mut n = u32::from(c - b'0');
                            for _ in 0..2 {
                                let Some(d @ b'0'..=b'7') = self.peek() else { break };
                                n = n * 8 + u32::from(d - b'0');
                                self.at += 1;
                            }
                            out.push(n as u8);
                        }
                        c => out.push(c),
                    }
                }
                b => out.push(b),
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values() {
        assert_eq!(
            fields(br#"stack=[frame={level="0",func="main"},frame={level="1"}],names=["a","b"],n="",none=[]"#),
            json!({ "stack": [{ "level": "0", "func": "main" }, { "level": "1" }], "names": ["a", "b"], "n": "", "none": [] })
        );
        assert_eq!(fields(br#"v="\"a\\n\"\t{1, 2}""#), json!({ "v": "\"a\\n\"\t{1, 2}" }));
        // П is D0 9F: gdb escapes the second byte only
        assert_eq!(fields(b"f=\"/\xd0\\237\xc3\\251.c\""), json!({ "f": "/Пé.c" }));
    }

    #[test]
    fn broken_lines_come_to_an_end() {
        let whole = br#"a={b=["x\"\303\251",{c="d"}],e="f"},g="h""#;
        for n in 0..whole.len() {
            fields(&whole[..n]);
            let mut bent = whole.to_vec();
            bent[n] = b'!';
            fields(&bent);
        }
    }

    #[test]
    fn lines() {
        let said = Mutex::new(Vec::new());
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let (tx, mut rx) = oneshot::channel();
        waiting.lock().unwrap().as_mut().unwrap().insert(4, tx);
        for line in ["(gdb)", "*stopped,reason=\"exited\"", "~\"hi\\n\"", "4^error,msg=\"no\"", "4^done", "9^running", "42", "-5 apples", "@\"out\"", ""] {
            heard(line.as_bytes(), &waiting, &|n| said.lock().unwrap().push(n));
        }
        assert_eq!(rx.try_recv().unwrap(), Err("no".into()));
        let program = |s: &str| News::Program(s.into());
        assert_eq!(
            said.into_inner().unwrap(),
            [News::Record("stopped".into(), json!({ "reason": "exited" })), News::Console("hi\n".into()), News::Going, program("42\n"), program("-5 apples\n"), program("out")]
        );
    }

    #[tokio::test]
    async fn no_gdb_and_a_gdb_that_dies() {
        let env = std::env::vars().collect();
        let e = Gdb::start("no-such-gdb", ".", &env, |_| {}).err().unwrap();
        assert!(e.starts_with("couldn't run no-such-gdb"), "{e}");
        #[cfg(unix)]
        {
            // `false` ends at once, whatever it's asked
            let gdb = Gdb::start("false", ".", &env, |_| {}).unwrap();
            assert_eq!(gdb.ask("-exec-run").await, Err(GONE.into()));
            timeout(Duration::from_secs(5), gdb.gone()).await.unwrap();
            assert_eq!(gdb.ask("-exec-run").await, Err(GONE.into()));
        }
    }
}
