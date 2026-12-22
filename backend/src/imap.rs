//! Reading mail from a server, over IMAP: numbered commands, and answers that
//! are lines, except that a text can come as `{12}`, a new line, and then 12
//! bytes with anything in them.
//!
//! ```text
//! 5 UID FETCH 7 (UID BODY.PEEK[])          we ask
//! * 3 FETCH (UID 7 BODY[] {1234}           what we asked for...
//! From: ...
//! 5 OK done                                ...and that was all
//! ```

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

use crate::net::{self, Boxed};

const PATIENCE: Duration = Duration::from_secs(60);

/// A part of an answer
#[derive(Debug, PartialEq, Clone)]
pub enum Part {
    Text(Vec<u8>),
    List(Vec<Part>),
    /// Nothing there (different from an empty text)
    Nil,
}

impl Part {
    pub fn text(&self) -> String {
        match self {
            Part::Text(t) => String::from_utf8_lossy(t).into_owned(),
            _ => String::new(),
        }
    }
    pub fn list(&self) -> &[Part] {
        if let Part::List(l) = self { l } else { &[] }
    }
    /// The value after a name: `(UID 7 FLAGS (\Seen))`
    pub fn get(&self, name: &str) -> Option<&Part> {
        self.list().chunks(2).find(|p| matches!(&p[0], Part::Text(t) if t.eq_ignore_ascii_case(name.as_bytes())))?.get(1)
    }
}

/// How long the first whole answer in here is, if all of it has come
fn complete(buf: &[u8]) -> Option<usize> {
    let mut from = 0;
    loop {
        let end = from + buf.get(from..)?.windows(2).position(|w| w == b"\r\n")?;
        let line = &buf[from..end];
        let size = line.strip_suffix(b"}").and_then(|l| {
            let open = l.iter().rposition(|b| *b == b'{')?;
            std::str::from_utf8(&l[open + 1..]).ok()?.trim_end_matches('+').parse::<usize>().ok()
        });
        match size {
            Some(size) => from = end.checked_add(2)?.checked_add(size)?,
            None => return Some(end + 2),
        }
    }
}

/// Lists don't go deeper than this in anything a server really says
const DEEPEST: u32 = 50;

/// The parts of an answer
fn parts(mut s: &[u8]) -> Vec<Part> {
    several(&mut s, 0)
}

fn several(s: &mut &[u8], depth: u32) -> Vec<Part> {
    let mut out = vec![];
    loop {
        while let Some(b' ' | b'\r' | b'\n') = s.first() {
            *s = &s[1..];
        }
        let Some(first) = s.first() else { return out };
        match first {
            b')' => {
                *s = &s[1..];
                return out;
            }
            b'(' if depth < DEEPEST => {
                *s = &s[1..];
                out.push(Part::List(several(s, depth + 1)));
            }
            b'(' => *s = &s[1..],
            b'"' => out.push(quoted(s)),
            b'{' => out.push(counted(s)),
            _ => out.push(word(s)),
        }
    }
}

fn quoted(s: &mut &[u8]) -> Part {
    let mut text = vec![];
    let mut i = 1;
    while i < s.len() && s[i] != b'"' {
        i += (s[i] == b'\\') as usize;
        text.extend(s.get(i));
        i += 1;
    }
    *s = s.get(i + 1..).unwrap_or_default();
    Part::Text(text)
}

fn counted(s: &mut &[u8]) -> Part {
    let close = s.iter().position(|b| *b == b'}').unwrap_or(s.len() - 1);
    let size = std::str::from_utf8(s.get(1..close).unwrap_or_default()).ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    // } and the new line
    let rest = s.get(close + 3..).unwrap_or_default();
    let (text, after) = rest.split_at(size.min(rest.len()));
    *s = after;
    Part::Text(text.into())
}

/// Anything else, up to a space: `BODY[HEADER.FIELDS (DATE FROM)]` is one word
fn word(s: &mut &[u8]) -> Part {
    let mut inside = false;
    let end = s.iter().position(|b| {
        inside = (inside || *b == b'[') && *b != b']';
        !inside && matches!(b, b' ' | b'(' | b')' | b'\r' | b'\n')
    });
    let (word, rest) = s.split_at(end.unwrap_or(s.len()));
    *s = rest;
    if word.eq_ignore_ascii_case(b"NIL") { Part::Nil } else { Part::Text(word.into()) }
}

/// "text" for a command, on one line
pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace(['\r', '\n'], "").replace('\\', r"\\").replace('"', "\\\""))
}

/// Something the server says: `* 3 EXISTS`, `5 OK done`, `+ idling`
struct Said {
    tag: String,
    rest: Vec<u8>,
}

pub struct Imap {
    stream: Boxed,
    buf: Vec<u8>,
    last: u32,
    /// The folder that's open, and how many messages it has
    pub folder: Option<String>,
    pub count: u32,
    /// It can tell us about new mail
    pub idles: bool,
}

impl Imap {
    pub async fn connect(host: &str, port: u16, tls: bool, user: &str, password: &str) -> Result<Self, String> {
        let mut stream = net::connect(host, port).await?;
        if tls {
            stream = net::secure(stream, host, None).await?;
        }
        let mut imap = Imap { stream, buf: vec![], last: 0, folder: None, count: 0, idles: false };
        let hello = imap.next().await?;
        if hello.rest.starts_with(b"BYE") {
            return Err(format!("{host} says: {}", String::from_utf8_lossy(&hello.rest)));
        }
        if !tls && !net::is_local(host) {
            // from here on it's private, or there's no password sent at all
            imap.ask("STARTTLS").await?;
            if !imap.buf.is_empty() {
                return Err(format!("{host} said something it shouldn't have before the connection was secure"));
            }
            imap.stream = net::secure(imap.stream, host, None).await?;
        }
        imap.ask(&format!("LOGIN {} {}", quote(user), quote(password))).await.map_err(|e| format!("Couldn't log in to {host}: {e}"))?;
        let can = imap.ask("CAPABILITY").await?;
        imap.idles = can.iter().flatten().any(|c| c.text().eq_ignore_ascii_case("IDLE"));
        Ok(imap)
    }

    /// Whatever has been read stays in `buf` if this is dropped half way
    async fn next(&mut self) -> Result<Said, String> {
        loop {
            if let Some(size) = complete(&self.buf) {
                let line: Vec<u8> = self.buf.drain(..size).collect();
                let space = line.iter().position(|b| *b == b' ').unwrap_or(line.len() - 2);
                return Ok(Said { tag: String::from_utf8_lossy(&line[..space]).into_owned(), rest: line[space + 1..].into() });
            }
            match self.stream.read_buf(&mut self.buf).await {
                Ok(0) => return Err("the mail server closed the connection".into()),
                Ok(_) => {}
                Err(e) => return Err(format!("the connection to the mail server broke: {e}")),
            }
        }
    }
    async fn patiently(&mut self) -> Result<Said, String> {
        timeout(PATIENCE, self.next()).await.map_err(|_| "the mail server doesn't answer")?
    }

    async fn send(&mut self, line: &str) -> Result<(), String> {
        let sent = async {
            self.stream.write_all(format!("{line}\r\n").as_bytes()).await?;
            self.stream.flush().await
        };
        sent.await.map_err(|e| format!("the connection to the mail server broke: {e}"))
    }

    /// Keep the count right, whenever the server says there are more or fewer
    fn note(&mut self, said: &[Part]) {
        if let [n, what, ..] = said
            && let Ok(n) = n.text().parse()
        {
            match what.text().as_str() {
                "EXISTS" => self.count = n,
                "EXPUNGE" => self.count = self.count.saturating_sub(1),
                _ => {}
            }
        }
    }

    /// A command, and all that it's answered with
    pub async fn ask(&mut self, command: &str) -> Result<Vec<Vec<Part>>, String> {
        self.last += 1;
        let tag = format!("m{}", self.last);
        self.send(&format!("{tag} {command}")).await?;
        self.answers(&tag).await
    }

    async fn answers(&mut self, tag: &str) -> Result<Vec<Vec<Part>>, String> {
        let mut all = vec![];
        loop {
            let said = self.patiently().await?;
            if said.tag == tag {
                let text = String::from_utf8_lossy(&said.rest);
                let text = text.trim();
                return match text.split_once(' ').unwrap_or((text, "")) {
                    ("OK", _) => Ok(all),
                    // without the [CODE] in front
                    (_, why) => Err(why.strip_prefix('[').and_then(|w| w.split_once("] ")).map_or(why, |(_, w)| w).into()),
                };
            }
            if said.tag == "*" {
                let said = parts(&said.rest);
                self.note(&said);
                all.push(said);
            }
        }
    }

    pub async fn open(&mut self, folder: &str) -> Result<(), String> {
        if self.folder.as_deref() == Some(folder) {
            // the same one: is there anything new?
            return self.ask("NOOP").await.map(drop);
        }
        (self.folder, self.count) = (None, 0);
        self.ask(&format!("SELECT {}", quote(&to_utf7(folder)))).await?;
        self.folder = Some(folder.into());
        Ok(())
    }

    /// Ask to be told about new mail. Not to be dropped half way, unlike the
    /// waiting itself: the server has to have heard it before it hears DONE.
    pub async fn start_idling(&mut self) -> Result<(), String> {
        self.last += 1;
        self.send(&format!("m{} IDLE", self.last)).await?;
        loop {
            let said = self.patiently().await?;
            match said.tag.as_str() {
                "+" => return Ok(()),
                "*" => self.note(&parts(&said.rest)),
                _ => return Err("the mail server won't idle".into()),
            }
        }
    }
    /// Wait until there are more messages than `before`
    pub async fn news(&mut self, before: u32) -> Result<u32, String> {
        while self.count <= before {
            let said = self.next().await?;
            self.note(&parts(&said.rest));
        }
        Ok(self.count)
    }
    pub async fn stop_idling(&mut self) -> Result<(), String> {
        self.send("DONE").await?;
        let tag = format!("m{}", self.last);
        self.answers(&tag).await.map(drop)
    }

    pub async fn goodbye(mut self) {
        let _ = timeout(Duration::from_secs(2), self.ask("LOGOUT")).await;
    }
}

// ---- folder names -------------------------------------------------------
// Written in a UTF-7 of IMAP's own: "Входящие" is "&BBIERQQ+BDQETwRJBDgENQ-"

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";

pub fn to_utf7(name: &str) -> String {
    fn flush(units: &mut Vec<u16>, out: &mut String) {
        if units.is_empty() {
            return;
        }
        let (mut bits, mut n) = (0u32, 0);
        out.push('&');
        for unit in units.drain(..) {
            bits = bits << 16 | unit as u32;
            n += 16;
            while n >= 6 {
                n -= 6;
                out.push(LETTERS[(bits >> n & 63) as usize] as char);
            }
            bits &= (1 << n) - 1;
        }
        if n > 0 {
            out.push(LETTERS[(bits << (6 - n) & 63) as usize] as char);
        }
        out.push('-');
    }
    let (mut out, mut units) = (String::new(), vec![]);
    for c in name.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut units, &mut out);
            out.push(c);
            if c == '&' {
                out.push('-');
            }
        } else {
            units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        }
    }
    flush(&mut units, &mut out);
    out
}

pub fn from_utf7(name: &str) -> String {
    let (mut out, mut rest) = (String::new(), name);
    while let Some((before, after)) = rest.split_once('&') {
        out += before;
        let Some((coded, more)) = after.split_once('-') else { return name.into() };
        rest = more;
        if coded.is_empty() {
            out.push('&');
            continue;
        }
        let (mut bits, mut n, mut units) = (0u32, 0, vec![]);
        for b in coded.bytes() {
            let Some(v) = LETTERS.iter().position(|l| *l == b) else { return name.into() };
            bits = bits << 6 | v as u32;
            n += 6;
            if n >= 16 {
                n -= 16;
                units.push((bits >> n) as u16);
                bits &= (1 << n) - 1;
            }
        }
        out += &String::from_utf16_lossy(&units);
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Part {
        Part::Text(s.into())
    }

    #[test]
    fn takes_answers_apart() {
        let said = b"3 FETCH (UID 7 FLAGS (\\Seen $x) BODY[HEADER.FIELDS (DATE FROM)] {9}\r\na)\r\n(\"b\r\n X \"q\\\"\\\\\" Y NIL)\r\n";
        assert_eq!(complete(said), Some(said.len()));
        assert_eq!(complete(&said[..said.len() - 1]), None);
        assert_eq!(complete(b"* OK a\r\n* OK"), Some(8));
        assert_eq!(complete(b"* {99999999999999999999}\r\n"), Some(26), "not a size");
        assert_eq!(complete(b"* {18446744073709551615}\r\n"), None);
        let p = parts(said);
        assert_eq!((&p[0], &p[1]), (&t("3"), &t("FETCH")));
        assert_eq!(p[2].get("uid"), Some(&t("7")));
        assert_eq!(p[2].get("FLAGS").unwrap().list(), [t("\\Seen"), t("$x")]);
        assert_eq!(p[2].get("BODY[HEADER.FIELDS (DATE FROM)]"), Some(&t("a)\r\n(\"b\r\n")));
        assert_eq!((p[2].get("X"), p[2].get("Y")), (Some(&t("q\"\\")), Some(&Part::Nil)));
        // nonsense is no reason to fall over
        for bad in ["(((", "\"abc", "{5}", "{", ")", "\"\\", "a[b", "{9}\r\nab"] {
            parts(bad.as_bytes());
        }
        parts("(".repeat(100_000).as_bytes());
    }

    #[test]
    fn folder_names() {
        for (name, coded) in [("INBOX", "INBOX"), ("a & b", "a &- b"), ("Entwürfe", "Entw&APw-rfe"), ("Входящие", "&BBIERQQ+BDQETwRJBDgENQ-"), ("😀", "&2D3eAA-")] {
            assert_eq!(to_utf7(name), coded);
            assert_eq!(from_utf7(coded), name);
        }
        assert_eq!(from_utf7("AT&T"), "AT&T");
        assert_eq!(quote("a\"b\\\r\nX LOGOUT"), "\"a\\\"b\\\\X LOGOUT\"");
    }
}
