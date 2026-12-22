//! IRC, for Libera.Chat's ##c++-basic and friends. Signs you in as it connects
//! (SASL): with a password from the keyring, or with a certificate of yours
//! (CertFP). The connection is kept while the window reloads, and made again
//! when it breaks.
//!
//! A line of IRC: `:alice!a@host PRIVMSG #c++-basic :hi there`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use crate::config::Config;
use crate::files::by_name;
use crate::net::{self, Boxed, Identity};
use crate::paths::expand;
use crate::rpc::{Answer, Windows, answer};
use crate::secrets;

/// What the server says to you, rather than to a channel
const SERVER: &str = "(server)";
const KEYRING: &str = "cpp-path-workbench-irc";
const MAX_LINES: usize = 2000;
/// Quiet for this long: ask whether it's still there...
const QUIET: Duration = Duration::from_secs(60);
/// ...and after this long with no answer, it isn't
const GONE: Duration = Duration::from_secs(60);
const TRIES: u32 = 10;

#[derive(Serialize, Clone, Default)]
struct Status {
    /// disconnected, connecting, connected or reconnecting
    state: &'static str,
    nick: String,
    server: String,
    error: String,
}

/// A channel, a person, or the server
struct Buffer {
    name: String,
    lines: Vec<Line>,
    users: Vec<String>,
    topic: String,
}
impl Buffer {
    fn kind(&self) -> &'static str {
        match () {
            () if self.name == SERVER => "server",
            () if is_channel(&self.name) => "channel",
            () => "query",
        }
    }
}

#[derive(Serialize, Clone)]
struct Line {
    time: i64,
    /// msg, action, notice, join, part, topic, info or error
    kind: &'static str,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    nick: Option<String>,
    /// You said it
    #[serde(rename = "self", skip_serializing_if = "std::ops::Not::not")]
    mine: bool,
}

pub struct Irc {
    config: Arc<Config>,
    windows: Arc<Windows>,
    now: Mutex<Now>,
}

struct Now {
    status: Status,
    buffers: Vec<Buffer>,
    session: Option<Session>,
}

/// Dropping `say` says goodbye
struct Session {
    say: UnboundedSender<String>,
    task: JoinHandle<()>,
}

/// Who and where, from Settings
struct Account {
    host: String,
    port: u16,
    tls: bool,
    nick: String,
    user: String,
    real_name: String,
    channels: Vec<String>,
    login: Option<Login>,
    identity: Option<Identity>,
}
enum Login {
    Password { account: String, password: String },
    Certificate,
}

fn is_channel(name: &str) -> bool {
    name.starts_with(['#', '&'])
}

impl Irc {
    pub fn new(config: Arc<Config>, windows: Arc<Windows>) -> Arc<Self> {
        let server = Buffer { name: SERVER.into(), lines: vec![], users: vec![], topic: String::new() };
        let status = Status { state: "disconnected", ..Status::default() };
        Arc::new(Irc { config, windows, now: Mutex::new(Now { status, buffers: vec![server], session: None }) })
    }

    /// Connect by itself, if that's in Settings
    pub async fn start(self: Arc<Self>) {
        let set = self.config.get();
        if set["irc"]["autoConnect"] == true && !self.config.text("/irc/nick").is_empty() {
            sleep(Duration::from_millis(500)).await;
            if let Err(e) = self.connect().await {
                self.say(SERVER, "error", e);
            }
        }
    }

    pub async fn call(self: &Arc<Self>, method: &str, params: &str) -> Answer {
        let p: Value = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        let given = |key: &str| p[key].as_str().unwrap_or_default();
        match method {
            "irc.connect" => answer(self.connect().await?),
            "irc.disconnect" => answer(self.disconnect().await),
            "irc.send" => answer(self.typed(given("buffer"), given("text")).await?),
            "irc.state" => {
                let now = self.now.lock().unwrap();
                let one = |b: &Buffer| json!({ "name": b.name, "type": b.kind(), "topic": b.topic, "users": b.users, "lines": b.lines[b.lines.len().saturating_sub(500)..] });
                answer(json!({ "status": now.status, "buffers": now.buffers.iter().map(one).collect::<Vec<_>>() }))
            }
            "irc.hasPassword" => {
                let user = self.keyring_user();
                answer(json!({ "stored": secrets::lookup(KEYRING, &user).await?.is_some(), "user": user }))
            }
            "irc.setPassword" => {
                let user = self.keyring_user();
                if user.starts_with('@') {
                    return Err("Set your nick (or account) first".into());
                }
                if given("password").is_empty() {
                    return Err("Type the password".into());
                }
                secrets::store(KEYRING, &user, given("password"), &format!("IRC {user} (MHDE)")).await?;
                answer(json!({ "user": user }))
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }

    fn set(&self, key: &str) -> String {
        self.config.text(&format!("/irc/{key}")).trim().to_string()
    }
    fn account_name(&self) -> String {
        Some(self.set("account")).filter(|a| !a.is_empty()).unwrap_or_else(|| self.set("nick"))
    }
    fn keyring_user(&self) -> String {
        format!("{}@{}", self.account_name(), self.set("host"))
    }

    // ---- what the window sees --------------------------------------------

    fn status(&self, change: impl FnOnce(&mut Status)) -> Status {
        let status = {
            let mut now = self.now.lock().unwrap();
            change(&mut now.status);
            now.status.clone()
        };
        self.windows.event("irc.status", &status);
        status
    }

    /// Change a buffer, after making it if need be
    fn with<T>(&self, name: &str, change: impl FnOnce(&mut Buffer) -> T) -> T {
        let mut now = self.now.lock().unwrap();
        let at = now.buffers.iter().position(|b| b.name.eq_ignore_ascii_case(name));
        let at = at.unwrap_or_else(|| {
            now.buffers.push(Buffer { name: name.into(), lines: vec![], users: vec![], topic: String::new() });
            self.tell_buffers(&now.buffers);
            now.buffers.len() - 1
        });
        change(&mut now.buffers[at])
    }

    fn tell_buffers(&self, all: &[Buffer]) {
        let each: Vec<_> = all.iter().map(|b| json!({ "name": b.name, "type": b.kind(), "topic": b.topic, "users": b.users.len() })).collect();
        self.windows.event("irc.buffers", each);
    }

    fn add(&self, buffer: &str, kind: &'static str, nick: Option<&str>, text: String, mine: bool) {
        let line = Line { time: jiff::Timestamp::now().as_millisecond(), kind, text, nick: nick.map(String::from), mine };
        let name = self.with(buffer, |b| {
            b.lines.push(line.clone());
            let extra = b.lines.len().saturating_sub(MAX_LINES);
            b.lines.drain(..extra);
            b.name.clone()
        });
        self.windows.event("irc.line", json!({ "buffer": name, "line": line }));
    }
    fn say(&self, buffer: &str, kind: &'static str, text: impl Into<String>) {
        self.add(buffer, kind, None, text.into(), false);
    }

    /// The buffers somebody is in
    fn with_person(&self, nick: &str) -> Vec<String> {
        self.now.lock().unwrap().buffers.iter().filter(|b| b.users.iter().any(|u| u == nick)).map(|b| b.name.clone()).collect()
    }

    // ---- connecting ------------------------------------------------------

    async fn connect(self: &Arc<Self>) -> Result<Status, String> {
        self.disconnect().await;
        let (account, how) = self.account().await?;
        let (host, port) = (account.host.clone(), account.port);
        let status = self.status(|s| *s = Status { state: "connecting", nick: account.nick.clone(), server: format!("{host}:{port}"), error: String::new() });
        self.say(SERVER, "info", format!("Connecting to {host}:{port}{}{how}...", if account.tls { " (TLS)" } else { "" }));
        let (say, said) = unbounded_channel();
        let irc = self.clone();
        let task = tokio::spawn(async move { irc.keep_connected(account, said).await });
        self.now.lock().unwrap().session = Some(Session { say, task });
        Ok(status)
    }

    async fn account(&self) -> Result<(Account, String), String> {
        let (set, nick) = (self.config.get(), self.set("nick"));
        let set = &set["irc"];
        if nick.is_empty() {
            return Err("Set your IRC nick in Settings first".into());
        }
        let or_nick = |s: String| if s.is_empty() { nick.clone() } else { s };
        let (account, file, method) = (self.account_name(), self.set("certFile"), self.set("login"));
        let (mut login, mut identity, mut how) = (None, None, String::new());
        if method == "sasl" {
            let user = self.keyring_user();
            let password = secrets::lookup(KEYRING, &user).await?.ok_or(format!("No IRC password in the keyring for {user}: Settings → IRC → Set IRC password"))?;
            how = format!(" as {account} (SASL)");
            login = Some(Login::Password { account, password });
        } else if method == "certfp" && file.is_empty() {
            return Err("CertFP login needs your certificate file (Settings → IRC)".into());
        } else if !file.is_empty() {
            identity = Some(Identity::read(&expand(&file), &file)?);
            how = " with your client certificate".into();
            if method == "certfp" {
                login = Some(Login::Certificate);
                how += " (SASL EXTERNAL)";
            }
        }
        let account = Account {
            host: self.set("host"),
            port: port(&set["port"]).ok_or("The IRC port in Settings isn't a number")?,
            tls: set["tls"] != false,
            user: or_nick(self.set("username")),
            real_name: or_nick(self.set("realname")),
            channels: set["channels"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).filter(|c| !c.is_empty()).map(String::from).collect(),
            nick,
            login,
            identity,
        };
        Ok((account, how))
    }

    /// Until you disconnect; or it breaks and can't be made again
    async fn keep_connected(self: Arc<Self>, account: Account, mut said: UnboundedReceiver<String>) {
        let mut attempt = 0;
        loop {
            let mut link = Link { irc: &self, account: &account, nick: account.nick.clone(), registered: false, offers: vec![], names: vec![] };
            let Some(why) = link.run(&mut said).await else { return };
            if link.registered {
                attempt = 0;
            }
            // one that has never worked isn't going to by trying again
            let worked = link.registered || attempt > 0;
            self.status(|s| s.error = why.clone());
            self.say(SERVER, "error", format!("Connection problem: {why}"));
            attempt += 1;
            if !worked || attempt > TRIES {
                self.status(|s| s.state = "disconnected");
                return;
            }
            self.status(|s| s.state = "reconnecting");
            self.say(SERVER, "info", format!("Reconnecting (attempt {attempt})..."));
            let until = Instant::now() + Duration::from_secs((1 << attempt.min(6)).min(60));
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(until) => break,
                    line = said.recv() => if line.is_none() { return },
                }
            }
        }
    }

    async fn disconnect(&self) -> Status {
        let session = self.now.lock().unwrap().session.take();
        if let Some(Session { say, task }) = session {
            drop(say);
            // it says goodbye, if there's anyone to say it to
            let stop = task.abort_handle();
            if timeout(Duration::from_secs(1), task).await.is_err() {
                stop.abort();
            }
        }
        self.status(|s| s.state = "disconnected")
    }
    pub async fn stop(&self) {
        self.disconnect().await;
    }

    // ---- typing ----------------------------------------------------------

    /// Text is a message, and /commands do what they do in other IRC programs
    async fn typed(&self, buffer: &str, text: &str) -> Result<bool, String> {
        let (say, nick) = {
            let now = self.now.lock().unwrap();
            let session = now.session.as_ref().filter(|_| now.status.state == "connected").ok_or("Not connected to IRC")?;
            (session.say.clone(), now.status.nick.clone())
        };
        let send = |line: String| drop(say.send(line));
        let here = Some(buffer).filter(|b| !b.is_empty() && *b != SERVER).ok_or("Pick a channel or person to talk to (or use /msg)");
        let message = |to: &str, text: &str| {
            for part in in_pieces(text) {
                send(format!("PRIVMSG {to} :{part}"));
            }
        };
        let command = match text.strip_prefix('/') {
            Some(rest) if !rest.starts_with('/') => rest,
            // "//x" says "/x"
            slash => {
                let text = slash.unwrap_or(text);
                let to = here?;
                message(to, text);
                self.add(to, "msg", Some(&nick), text.into(), true);
                return Ok(true);
            }
        };
        let (command, arg) = command.split_once(' ').unwrap_or((command, ""));
        let arg = arg.trim_start();
        let (first, rest) = arg.split_once(' ').unwrap_or((arg, ""));
        let needed = |what: &str| if first.is_empty() { Err(format!("/{command} needs {what}")) } else { Ok(first) };
        match command.to_lowercase().as_str() {
            "join" | "j" => send(format!("JOIN {} {rest}", needed("a channel")?).trim_end().into()),
            "part" | "leave" if is_channel(first) => send(format!("PART {first} :{rest}")),
            "part" | "leave" => send(format!("PART {} :{arg}", here?)),
            "msg" | "query" => {
                let to = needed("a name")?;
                self.with(to, |_| ());
                if !rest.is_empty() {
                    message(to, rest);
                    self.add(to, "msg", Some(&nick), rest.into(), true);
                }
            }
            "me" => {
                let to = here?;
                send(format!("PRIVMSG {to} :\u{1}ACTION {arg}\u{1}"));
                self.add(to, "action", Some(&nick), arg.into(), true);
            }
            "notice" => send(format!("NOTICE {} :{rest}", needed("a name")?)),
            "nick" => send(format!("NICK {}", needed("a nick")?)),
            "topic" if arg.is_empty() => send(format!("TOPIC {}", here?)),
            "topic" => send(format!("TOPIC {} :{arg}", here?)),
            "whois" => send(format!("WHOIS {}", needed("a nick")?)),
            "ns" | "nickserv" => {
                message("NickServ", arg);
                self.add(SERVER, "msg", Some(&nick), format!("-> NickServ: {arg}"), true);
            }
            "cs" | "chanserv" => message("ChanServ", arg),
            "raw" | "quote" => send(arg.into()),
            "quit" => {
                self.disconnect().await;
            }
            "close" => {
                let name = here?;
                let mut now = self.now.lock().unwrap();
                now.buffers.retain(|b| !b.name.eq_ignore_ascii_case(name));
                self.tell_buffers(&now.buffers);
            }
            _ => return Err(format!("Unknown command /{command}. Try /join /part /msg /me /nick /topic /whois /ns /raw /quit")),
        }
        Ok(true)
    }
}

fn port(v: &Value) -> Option<u16> {
    v.as_u64().and_then(|p| p.try_into().ok()).or_else(|| v.as_str()?.trim().parse().ok())
}

/// A line of IRC is at most 512 bytes: a long message is sent in several
fn in_pieces(text: &str) -> Vec<&str> {
    const MOST: usize = 350;
    let mut pieces = vec![];
    for mut line in text.split(['\r', '\n']).filter(|l| !l.is_empty()) {
        while line.len() > MOST {
            let mut end = MOST;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            let at = line[..end].rfind(' ').filter(|i| *i > MOST / 2).unwrap_or(end);
            pieces.push(&line[..at]);
            line = line[at..].trim_start();
        }
        pieces.push(line);
    }
    pieces
}

// ---- the server's side ------------------------------------------------------

/// `:nick!user@host COMMAND one two :the last one, with spaces`
struct Said<'a> {
    from: &'a str,
    command: &'a str,
    args: Vec<&'a str>,
}
impl<'a> Said<'a> {
    fn parse(line: &'a str) -> Self {
        // tags: things we didn't ask for
        let line = if line.starts_with('@') { line.split_once(' ').map_or("", |(_, l)| l) } else { line }.trim_start();
        let (from, mut rest) = line.strip_prefix(':').map_or(("", line), |l| l.split_once(' ').unwrap_or((l, "")));
        let mut words = vec![];
        loop {
            rest = rest.trim_start_matches(' ');
            if let Some(last) = rest.strip_prefix(':').filter(|_| !words.is_empty()) {
                words.push(last);
                break;
            }
            let (word, more) = rest.split_once(' ').unwrap_or((rest, ""));
            if word.is_empty() {
                break;
            }
            words.push(word);
            rest = more;
        }
        let command = if words.is_empty() { "" } else { words.remove(0) };
        Said { from, command, args: words }
    }
    fn nick(&self) -> &'a str {
        self.from.split('!').next().unwrap_or_default()
    }
    fn arg(&self, i: usize) -> &'a str {
        self.args.get(i).copied().unwrap_or_default()
    }
    fn last(&self) -> &'a str {
        self.args.last().copied().unwrap_or_default()
    }
}

/// One connection, from start to end
struct Link<'a> {
    irc: &'a Irc,
    account: &'a Account,
    nick: String,
    registered: bool,
    /// What the server says it can do, while it's telling us
    offers: Vec<String>,
    /// Who is in a channel, while it's telling us
    names: Vec<String>,
}

type Out = WriteHalf<Boxed>;

impl Link<'_> {
    /// Why it ended, or None if you ended it
    async fn run(&mut self, said: &mut UnboundedReceiver<String>) -> Option<String> {
        let opening = async {
            let stream = net::connect(&self.account.host, self.account.port).await?;
            if self.account.tls { net::secure(stream, &self.account.host, self.account.identity.as_ref()).await } else { Ok(stream) }
        };
        tokio::pin!(opening);
        let stream = loop {
            tokio::select! {
                opened = &mut opening => match opened {
                    Ok(s) => break s,
                    Err(why) => return Some(why),
                },
                line = said.recv() => line.map(drop)?,
            }
        };
        let (read, mut out) = tokio::io::split(stream);
        let ended = self.talk(BufReader::new(read), &mut out, said).await;
        if ended.is_none() {
            let _ = timeout(Duration::from_millis(500), async {
                out.write_all(b"QUIT :MHDE\r\n").await?;
                out.shutdown().await
            })
            .await;
        }
        ended
    }

    async fn talk(&mut self, mut read: BufReader<ReadHalf<Boxed>>, out: &mut Out, said: &mut UnboundedReceiver<String>) -> Option<String> {
        let a = self.account;
        let mut hello = vec![];
        if a.login.is_some() {
            hello.push("CAP LS 302".to_string());
        }
        hello.extend([format!("NICK {}", a.nick), format!("USER {} 0 * :{}", a.user, a.real_name)]);
        for line in hello {
            if let Some(why) = send(out, &line).await {
                return Some(why);
            }
        }
        let (mut line, mut heard, mut asked) = (vec![], Instant::now(), false);
        loop {
            tokio::select! {
                // (what has been read of a line stays in `line` if this is dropped)
                got = read.read_until(b'\n', &mut line) => {
                    match got {
                        Ok(0) => return Some("the server closed the connection".into()),
                        Err(e) => return Some(e.to_string()),
                        Ok(_) => {}
                    }
                    (heard, asked) = (Instant::now(), false);
                    let text = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
                    line.clear();
                    for reply in self.heard(&text) {
                        if let Some(why) = send(out, &reply).await { return Some(why) }
                    }
                }
                typed = said.recv() => if let Some(why) = send(out, &typed?).await { return Some(why) },
                _ = tokio::time::sleep_until(heard + QUIET), if !asked => {
                    asked = true;
                    if let Some(why) = send(out, "PING :mhde").await { return Some(why) }
                }
                _ = tokio::time::sleep_until(heard + QUIET + GONE), if asked => return Some("the server stopped answering".into()),
            }
        }
    }

    /// What to do about a line; the answers to send
    fn heard(&mut self, line: &str) -> Vec<String> {
        let (irc, m) = (self.irc, Said::parse(line));
        let nick = m.nick();
        let info = |text: String| irc.say(SERVER, "info", text);
        match m.command {
            "PING" => return vec![format!("PONG :{}", m.last())],
            "CAP" => return self.capabilities(&m),
            "AUTHENTICATE" => return self.log_in(m.arg(0)),
            // logged in; and whether that went well
            "900" => info(format!("Logged in to your account {}", m.arg(2))),
            "903" => return vec!["CAP END".into()],
            "902" | "904" | "905" => return self.login_failed(m.last()),
            "001" => {
                self.registered = true;
                self.nick = m.arg(0).into();
                irc.status(|s| {
                    s.state = "connected";
                    s.nick = m.arg(0).into();
                    s.error.clear();
                });
                info(format!("Connected as {}", self.nick));
                return self.account.channels.iter().map(|c| format!("JOIN {c}")).collect();
            }
            // the message of the day
            "372" => info(m.last().into()),
            "PRIVMSG" | "NOTICE" => return self.message(&m),
            "JOIN" => {
                irc.with(m.arg(0), |b| {
                    if !b.users.iter().any(|u| u == nick) {
                        b.users.push(nick.into());
                    }
                });
                irc.add(m.arg(0), "join", Some(nick), format!("{nick} joined"), false);
            }
            "PART" => self.left(m.arg(0), nick, format!("{nick} left{}", because(m.arg(1)))),
            "KICK" => self.left(m.arg(0), m.arg(1), format!("{} was kicked by {nick}{}", m.arg(1), because(m.arg(2)))),
            "QUIT" => {
                for buffer in irc.with_person(nick) {
                    self.left(&buffer, nick, format!("{nick} quit{}", because(m.arg(0))));
                }
            }
            "NICK" => {
                let new = m.arg(0);
                if nick == self.nick {
                    self.nick = new.into();
                    irc.status(|s| s.nick = new.into());
                }
                for buffer in irc.with_person(nick) {
                    irc.with(&buffer, |b| b.users.iter_mut().filter(|u| *u == nick).for_each(|u| *u = new.into()));
                    irc.say(&buffer, "info", format!("{nick} is now {new}"));
                }
            }
            "332" => self.topic(m.arg(1), m.last()),
            "TOPIC" => self.topic(m.arg(0), m.last()),
            "331" => irc.say(m.arg(1), "topic", "Topic: "),
            "353" => self.names.extend(m.last().split_whitespace().map(|n| n.trim_start_matches(['~', '&', '@', '%', '+']).to_string())),
            "366" => {
                let mut users = std::mem::take(&mut self.names);
                users.sort_by(|a, b| by_name(a, b));
                let name = irc.with(m.arg(1), |b| {
                    b.users = users.clone();
                    b.name.clone()
                });
                irc.windows.event("irc.users", json!({ "buffer": name, "users": users }));
            }
            // whois
            "311" => info(format!("{}: {}@{} {}", m.arg(1), m.arg(2), m.arg(3), m.last())),
            "319" => info(format!("{} is in {}", m.arg(1), m.last())),
            "330" => info(format!("{} is logged in as {}", m.arg(1), m.arg(2))),
            "433" => {
                irc.say(SERVER, "error", format!("Nick {0} is in use.{1}", m.arg(1), if self.registered { format!(" Try /nick {}_", m.arg(1)) } else { String::new() }));
                if !self.registered {
                    // there's no connection without one
                    self.nick = format!("{}_", m.arg(1));
                    return vec![format!("NICK {}", self.nick)];
                }
            }
            "ERROR" => irc.say(SERVER, "error", m.last()),
            code if code.len() == 3 && code.starts_with(['4', '5']) && code != "422" => {
                let about = m.args.get(1..m.args.len().saturating_sub(1)).unwrap_or_default().join(" ");
                irc.say(SERVER, "error", if about.is_empty() { m.last().into() } else { format!("{about}: {}", m.last()) });
            }
            _ => {}
        }
        vec![]
    }

    fn capabilities(&mut self, m: &Said) -> Vec<String> {
        match m.arg(1) {
            "LS" => {
                self.offers.extend(m.last().split_whitespace().map(String::from));
                // "CAP * LS * :" has more to come
                if m.args.len() > 3 {
                    return vec![];
                }
                let sasl = self.offers.iter().any(|o| o == "sasl" || o.starts_with("sasl="));
                if sasl { vec!["CAP REQ :sasl".into()] } else { self.login_failed("this server has no SASL") }
            }
            "ACK" => vec![format!("AUTHENTICATE {}", if matches!(self.account.login, Some(Login::Certificate)) { "EXTERNAL" } else { "PLAIN" })],
            "NAK" => self.login_failed("the server won't do SASL"),
            _ => vec![],
        }
    }

    fn log_in(&self, asked: &str) -> Vec<String> {
        match &self.account.login {
            Some(Login::Password { account, password }) if asked == "+" => {
                let words = BASE64_STANDARD.encode(format!("{account}\0{account}\0{password}"));
                // 400 at a time, and a + when the last was exactly that
                let mut lines: Vec<String> = words.as_bytes().chunks(400).map(|c| format!("AUTHENTICATE {}", String::from_utf8_lossy(c))).collect();
                if words.len().is_multiple_of(400) {
                    lines.push("AUTHENTICATE +".into());
                }
                lines
            }
            Some(Login::Certificate) => vec!["AUTHENTICATE +".into()],
            _ => vec![],
        }
    }

    fn login_failed(&self, why: &str) -> Vec<String> {
        self.irc.say(SERVER, "error", format!("SASL login failed ({why}). Check the account name and password in Settings → IRC; you're still connected, unidentified."));
        vec!["CAP END".into()]
    }

    fn message(&self, m: &Said) -> Vec<String> {
        let (from, to, text, notice) = (m.nick(), m.arg(0), m.last(), m.command == "NOTICE");
        let mine = from.eq_ignore_ascii_case(&self.nick);
        let service = from.contains('.') || ["NickServ", "ChanServ", "OperServ"].iter().any(|s| from.eq_ignore_ascii_case(s));
        let buffer = match () {
            () if is_channel(to) => to,
            () if from.is_empty() || (notice && service) => SERVER,
            () if mine => to,
            () => from,
        };
        // \x01ACTION waves\x01, and programs asking programs things
        let special = text.strip_prefix('\u{1}').map(|t| t.trim_end_matches('\u{1}'));
        let (kind, text) = match special {
            Some(t) if t.starts_with("ACTION ") => ("action", &t[7..]),
            Some("VERSION") if !notice => return vec![format!("NOTICE {from} :\u{1}VERSION MHDE\u{1}")],
            Some(_) => return vec![],
            None => (if notice { "notice" } else { "msg" }, text),
        };
        self.irc.add(buffer, kind, Some(from), text.into(), mine);
        vec![]
    }

    fn left(&self, buffer: &str, nick: &str, text: String) {
        self.irc.with(buffer, |b| b.users.retain(|u| u != nick));
        self.irc.add(buffer, "part", Some(nick), text, false);
    }

    fn topic(&self, channel: &str, topic: &str) {
        self.irc.with(channel, |b| b.topic = topic.into());
        self.irc.say(channel, "topic", format!("Topic: {topic}"));
    }
}

fn because(why: &str) -> String {
    if why.is_empty() { String::new() } else { format!(" ({why})") }
}

/// One line, whatever is in it. Why it couldn't be sent, if it couldn't.
async fn send(out: &mut Out, line: &str) -> Option<String> {
    let line: String = line.chars().filter(|c| !matches!(c, '\r' | '\n' | '\0')).collect();
    out.write_all(format!("{line}\r\n").as_bytes()).await.err().map(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lines() {
        let m = Said::parse("@time=x :alice!a@host PRIVMSG #c++ :hi: there  you");
        assert_eq!((m.nick(), m.command, m.arg(0), m.last()), ("alice", "PRIVMSG", "#c++", "hi: there  you"));
        let m = Said::parse("PING irc.example");
        assert_eq!((m.nick(), m.command, m.last()), ("", "PING", "irc.example"));
        assert_eq!(Said::parse(":a TOPIC #c :").args, ["#c", ""]);
        assert_eq!(Said::parse("").command, "");
    }

    #[test]
    fn long_messages_are_split() {
        assert_eq!(in_pieces("a\r\nQUIT\n"), ["a", "QUIT"], "a line break can't start a command");
        let words = "привет ".repeat(100);
        let pieces = in_pieces(&words);
        assert!(pieces.len() > 3 && pieces.iter().all(|p| p.len() <= 350 && !p.starts_with(' ')));
        assert_eq!(pieces.join(" ").trim(), words.trim());
        assert_eq!(in_pieces(&"x".repeat(701)).len(), 3);
    }

    /// A server that we play, and what the window would hear
    #[tokio::test]
    async fn a_nick_in_use_a_kick_and_a_goodbye() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let irc = Irc::new(Arc::new(Config::usual()), Arc::new(Windows::default()));
        let account = Account { host: "127.0.0.1".into(), port, tls: false, nick: "jo".into(), user: "jo".into(), real_name: "Jo".into(), channels: vec!["#c".into()], login: None, identity: None };
        let (say, said) = unbounded_channel();
        tokio::spawn({ let irc = irc.clone(); async move { irc.keep_connected(account, said).await } });
        let (s, _) = l.accept().await.unwrap();
        let (r, mut w) = s.into_split();
        let mut lines = BufReader::new(r).lines();
        let mut next = async || lines.next_line().await.unwrap().unwrap();
        assert_eq!((next().await, next().await), ("NICK jo".into(), "USER jo 0 * :Jo".into()));
        w.write_all(b":s 433 * jo :Nickname is already in use.\r\n").await.unwrap();
        assert_eq!(next().await, "NICK jo_");
        w.write_all(b":s 001 jo_ :Welcome\r\n").await.unwrap();
        assert_eq!(next().await, "JOIN #c");
        w.write_all(b":jo_!u@h JOIN #c\r\n:s 353 jo_ = #c :jo_ @alice +bob\r\n:s 366 jo_ #c :End\r\n:alice!a@h KICK #c bob :spam\r\n:alice!a@h PRIVMSG jo_ :\x01VERSION\x01\r\n:alice!a@h PRIVMSG jo_ :psst\r\nPING :x\r\n").await.unwrap();
        assert_eq!((next().await, next().await), ("NOTICE alice :\u{1}VERSION MHDE\u{1}".into(), "PONG :x".into()));
        {
            let now = irc.now.lock().unwrap();
            let c = now.buffers.iter().find(|b| b.name == "#c").unwrap();
            assert_eq!(c.users, ["alice", "jo_"]);
            assert_eq!(c.lines.last().unwrap().text, "bob was kicked by alice (spam)");
            assert_eq!(now.buffers.iter().find(|b| b.name == "alice").unwrap().lines[0].text, "psst");
        }
        say.send("PRIVMSG #c :a\r\nQUIT".into()).unwrap();
        assert_eq!(next().await, "PRIVMSG #c :aQUIT");
        drop(say);
        assert_eq!(next().await, "QUIT :MHDE");
    }
}
