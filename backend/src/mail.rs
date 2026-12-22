//! Mail, the NeoMutt way: plain text, threads, reply to all, patches you can
//! apply with git am. IMAP for reading ([`crate::imap`]), SMTP for sending. The
//! password comes from the keyring.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use lettre::message::{Mailbox, Mailboxes, SinglePart, header};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use mail_parser::{Address, HeaderValue, MessageParser, MimeHeaders};
use regex::Regex;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify};
use tokio::time::timeout;

use crate::config::Config;
use crate::imap::{Imap, Part, from_utf7};
use crate::rpc::{Answer, Windows, answer};
use crate::{git, net, secrets};

/// Servers hang up on a client that says nothing for half an hour
const IDLE_FOR: Duration = Duration::from_secs(25 * 60);

pub struct Mail {
    config: Arc<Config>,
    windows: Arc<Windows>,
    imap: Mutex<Option<Imap>>,
    /// Questions being asked, or waiting to be: waiting for new mail makes way
    asking: AtomicU32,
    make_way: Notify,
}

struct Account {
    address: String,
    name: String,
    service: String,
    set: Value,
}

impl Account {
    fn text(&self, key: &str) -> String {
        self.set[key].as_str().unwrap_or_default().trim().to_string()
    }
    fn port(&self, key: &str) -> Result<u16, String> {
        let v = &self.set[key];
        v.as_u64().and_then(|p| p.try_into().ok()).or_else(|| v.as_str()?.trim().parse().ok()).ok_or(format!("{key} in Settings isn't a port number"))
    }
    async fn password(&self) -> Result<String, String> {
        secrets::lookup(&self.service, &self.address).await?.ok_or(format!("No password in the keyring for {}. Enter your Gmail App Password in Settings → Mail.", self.address))
    }
}

impl Mail {
    pub fn new(config: Arc<Config>, windows: Arc<Windows>) -> Arc<Self> {
        Arc::new(Mail { config, windows, imap: Mutex::default(), asking: AtomicU32::new(0), make_way: Notify::new() })
    }

    pub async fn call(self: &Arc<Self>, method: &str, params: &str) -> Answer {
        let p: Value = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        let folder = p["folder"].as_str().unwrap_or("INBOX");
        let uid = || p["uid"].as_u64().or_else(|| p["uid"].as_str()?.parse().ok()).ok_or("Which message?");
        match method {
            "mail.status" => answer(self.status().await?),
            "mail.setPassword" => {
                let a = self.account()?;
                // Gmail shows App Passwords in groups of four: the spaces aren't part of it
                let password: String = p["password"].as_str().unwrap_or_default().split_whitespace().collect();
                if password.is_empty() {
                    return Err("Type the password".into());
                }
                secrets::store(&a.service, &a.address, &password, &format!("neomutt gmail ({})", a.address)).await?;
                self.disconnect().await;
                answer(true)
            }
            "mail.folders" => answer(self.folders().await?),
            "mail.list" => {
                let most = p["limit"].as_u64().or_else(|| self.config.get()["mail"]["fetchCount"].as_u64()).filter(|n| *n > 0).unwrap_or(200);
                answer(self.list(folder, most.min(10_000) as u32).await?)
            }
            "mail.read" => answer(self.read(folder, uid()?).await?),
            "mail.source" => answer(String::from_utf8_lossy(&self.source(folder, uid()?).await?)),
            "mail.send" => answer(self.send(&p).await?),
            "mail.apply" => {
                let mbox = self.source(folder, uid()?).await?;
                git::call("git.am", &json!({ "cwd": p["repo"], "mbox": String::from_utf8_lossy(&mbox) }).to_string()).await
            }
            "mail.disconnect" => {
                self.disconnect().await;
                answer(true)
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }

    fn account(&self) -> Result<Account, String> {
        let set = self.config.get()["mail"].take();
        let text = |key: &str| set[key].as_str().unwrap_or_default().trim().to_string();
        let a = Account { address: text("address"), name: text("name"), service: Some(text("keyringService")).filter(|s| !s.is_empty()).unwrap_or("neomutt".into()), set };
        if a.address.is_empty() { Err("Set your email address in Settings first".into()) } else { Ok(a) }
    }

    async fn status(&self) -> Result<Value, String> {
        let Ok(a) = self.account() else { return Ok(json!({ "configured": false, "hasPassword": false })) };
        let has = secrets::lookup(&a.service, &a.address).await?.is_some();
        // locked: somebody is using it
        let connected = self.imap.try_lock().map_or(true, |i| i.is_some());
        Ok(json!({ "configured": true, "hasPassword": has, "address": a.address, "connected": connected }))
    }

    pub async fn disconnect(&self) {
        self.asking.fetch_add(1, Ordering::SeqCst);
        self.make_way.notify_one();
        if let Some(imap) = self.imap.lock().await.take() {
            imap.goodbye().await;
        }
        self.asking.fetch_sub(1, Ordering::SeqCst);
    }

    /// Ask the server something, connecting first if need be, and opening the
    /// folder it's about. Afterwards, listen for new mail.
    async fn ask(self: &Arc<Self>, folder: Option<&str>, command: Command<'_>) -> Result<Vec<Vec<Part>>, String> {
        self.asking.fetch_add(1, Ordering::SeqCst);
        self.make_way.notify_one();
        let result = async {
            let mut held = self.imap.lock().await;
            // a connection from before may have broken since: once more, then
            if let Some(imap) = held.as_mut() {
                match ask(imap, folder, command).await {
                    Err(e) if is_broken(&e) => *held = None,
                    result => return result,
                }
            }
            let a = self.account()?;
            let host = a.text("imapHost");
            let mut imap = Imap::connect(&host, a.port("imapPort")?, a.set["imapSecure"] != false, &a.address, &a.password().await?).await?;
            let result = ask(&mut imap, folder, command).await;
            if !result.as_ref().is_err_and(|e| is_broken(e)) {
                *held = Some(imap);
            }
            result
        }
        .await;
        if self.asking.fetch_sub(1, Ordering::SeqCst) == 1 {
            let mail = self.clone();
            tokio::spawn(async move { mail.listen().await });
        }
        result
    }

    /// Until there's a question, or the connection breaks
    async fn listen(&self) {
        let mut held = self.imap.lock().await;
        while let Some(imap) = held.as_mut().filter(|i| i.idles && i.folder.is_some()) {
            if self.asking.load(Ordering::SeqCst) > 0 {
                return;
            }
            let before = imap.count;
            let news = match imap.start_idling().await {
                Ok(()) => tokio::select! {
                    news = timeout(IDLE_FOR, imap.news(before)) => news.unwrap_or(Ok(0)),
                    _ = self.make_way.notified() => Ok(0),
                },
                Err(e) => Err(e),
            };
            let fine = match news {
                Ok(count) => {
                    if count > 0 {
                        self.windows.event("mail.exists", json!({ "folder": imap.folder, "count": count }));
                    }
                    imap.stop_idling().await.is_ok()
                }
                Err(_) => false,
            };
            if !fine {
                *held = None;
            }
        }
    }

    async fn folders(self: &Arc<Self>) -> Result<Vec<Value>, String> {
        let said = self.ask(None, &|_| "LIST \"\" \"*\"".into()).await?;
        let folder = |line: &Vec<Part>| {
            let [what, flags, between, path] = line.as_slice() else { return None };
            let flags: Vec<String> = flags.list().iter().map(Part::text).collect();
            if what.text() != "LIST" || flags.iter().any(|f| f.eq_ignore_ascii_case("\\Noselect")) {
                return None;
            }
            let (path, between) = (from_utf7(&path.text()), between.text());
            let special = ["\\All", "\\Archive", "\\Drafts", "\\Flagged", "\\Junk", "\\Sent", "\\Trash"].into_iter().find(|s| flags.iter().any(|f| f.eq_ignore_ascii_case(s)));
            let special = special.unwrap_or(if path.eq_ignore_ascii_case("INBOX") { "\\Inbox" } else { "" });
            let name = if between.is_empty() { &path } else { path.rsplit(&between).next().unwrap_or(&path) };
            Some(json!({ "path": path, "name": name, "specialUse": special, "flags": flags, "delimiter": between }))
        };
        Ok(said.iter().filter_map(folder).collect())
    }

    /// The newest messages of a folder, oldest first
    async fn list(self: &Arc<Self>, folder: &str, most: u32) -> Result<Value, String> {
        const HEADERS: &str = "BODY.PEEK[HEADER.FIELDS (DATE SUBJECT FROM TO CC MESSAGE-ID IN-REPLY-TO REFERENCES LIST-ID)]";
        let command = |count: u32| match count {
            0 => String::new(),
            _ => format!("FETCH {}:* (UID FLAGS INTERNALDATE RFC822.SIZE {HEADERS})", count.saturating_sub(most) + 1),
        };
        let said = self.ask(Some(folder), &command).await?;
        let message = |line: &Vec<Part>| {
            let what = line.get(2).filter(|_| line[1].text() == "FETCH")?;
            let uid: u64 = what.get("UID")?.text().parse().ok()?;
            // (named as we asked, or nearly)
            let headers = what.list().chunks(2).find(|p| p[0].text().starts_with("BODY["))?.get(1)?;
            let Part::Text(headers) = headers else { return None };
            let mut mail = header_of(headers);
            let arrived = || {
                let when = what.get("INTERNALDATE")?.text();
                jiff::fmt::strtime::parse("%d-%b-%Y %H:%M:%S %z", when.trim()).ok()?.to_timestamp().ok().map(|t| iso(t.as_second()))
            };
            if mail["date"] == "" {
                mail["date"] = arrived().unwrap_or_else(|| iso(jiff::Timestamp::now().as_second())).into();
            }
            if mail["subject"] == "" {
                mail["subject"] = "(no subject)".into();
            }
            mail["uid"] = uid.into();
            mail["flags"] = what.get("FLAGS").map(|f| f.list().iter().map(Part::text).collect::<Vec<_>>()).into();
            mail["size"] = what.get("RFC822.SIZE").and_then(|s| s.text().parse::<u64>().ok()).into();
            Some(mail)
        };
        Ok(json!({ "folder": folder, "messages": said.iter().filter_map(message).collect::<Vec<_>>() }))
    }

    async fn source(self: &Arc<Self>, folder: &str, uid: u64) -> Result<Vec<u8>, String> {
        let said = self.ask(Some(folder), &|_| format!("UID FETCH {uid} (UID BODY.PEEK[])")).await?;
        let body = said.into_iter().find_map(|line| match line.get(2)?.get("BODY[]")? {
            Part::Text(t) => Some(t.clone()),
            _ => None,
        });
        body.ok_or("That message is gone".into())
    }

    async fn read(self: &Arc<Self>, folder: &str, uid: u64) -> Result<Value, String> {
        let raw = self.source(folder, uid).await?;
        // now it's read (unless the folder can't be changed: fine)
        let _ = self.ask(Some(folder), &|_| format!("UID STORE {uid} +FLAGS (\\Seen)")).await;
        let mut mail = shown(&raw);
        mail["uid"] = uid.into();
        mail["folder"] = folder.into();
        Ok(mail)
    }

    async fn send(&self, p: &Value) -> Result<Value, String> {
        let a = self.account()?;
        let given = |key: &str| p[key].as_str().unwrap_or_default().trim();
        let from = Mailbox::new(Some(a.name.clone()).filter(|n| !n.is_empty()), a.address.parse().map_err(|e| format!("{}: {e}", a.address))?);
        let id = message_id(&a.address)?;
        let message = compose(from, given("to"), given("cc"), given("subject"), p["text"].as_str().unwrap_or_default(), given("inReplyTo"), &p["references"], &id)?;
        let accepted: Vec<String> = message.envelope().to().iter().map(|a| a.to_string()).collect();

        let (host, port) = (a.text("smtpHost"), a.port("smtpPort")?);
        let secure = a.set["smtpSecure"].as_bool().unwrap_or(port == 465);
        let tls = || TlsParameters::new(host.clone()).map_err(|e| e.to_string());
        let tls = match () {
            () if secure => Tls::Wrapper(tls()?),
            // the password never goes over the network as it is
            () if !net::is_local(&host) => Tls::Required(tls()?),
            () => Tls::Opportunistic(tls()?),
        };
        let server = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host).port(port).tls(tls).credentials(Credentials::new(a.address.clone(), a.password().await?)).timeout(Some(Duration::from_secs(60))).build();
        server.send(message).await.map_err(|e| format!("Not sent: {e}{}", std::error::Error::source(&e).map(|s| format!(" ({s})")).unwrap_or_default()))?;
        Ok(json!({ "messageId": id, "accepted": accepted, "rejected": [] }))
    }
}

/// What to ask, given how many messages the folder has; "" for nothing
type Command<'a> = &'a (dyn Fn(u32) -> String + Send + Sync);

async fn ask(imap: &mut Imap, folder: Option<&str>, command: Command<'_>) -> Result<Vec<Vec<Part>>, String> {
    if let Some(folder) = folder {
        imap.open(folder).await?;
    }
    match command(imap.count).as_str() {
        "" => Ok(vec![]),
        command => imap.ask(command).await,
    }
}

/// Did the connection go, rather than the server say no?
fn is_broken(e: &str) -> bool {
    e.contains("mail server")
}

/// <something@your-domain>: not this computer's name, which is nobody's business
fn message_id(address: &str) -> Result<String, String> {
    let mut unique = [0; 16];
    getrandom::fill(&mut unique).map_err(|e| e.to_string())?;
    let unique: String = unique.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("<{unique}@{}>", address.rsplit('@').next().unwrap_or("localhost")))
}

/// Plain text exactly as you wrote it: no HTML, no lines joined up
#[allow(clippy::too_many_arguments)]
fn compose(from: Mailbox, to: &str, cc: &str, subject: &str, text: &str, reply_to: &str, references: &Value, id: &str) -> Result<Message, String> {
    let people = |given: &str| given.trim_end_matches([',', ' ']).parse::<Mailboxes>().map_err(|e| format!("{given}: {e}"));
    let one_line = |s: &str| s.split(['\r', '\n']).collect::<Vec<_>>().join(" ");
    let mut m = Message::builder().from(from).mailbox(header::To::from(people(to)?)).subject(one_line(subject)).message_id(Some(id.into())).user_agent("MHDE".into());
    if !cc.is_empty() {
        m = m.mailbox(header::Cc::from(people(cc)?));
    }
    if !reply_to.is_empty() {
        m = m.in_reply_to(one_line(reply_to));
    }
    let references: Vec<String> = references.as_array().into_iter().flatten().filter_map(|r| r.as_str()).map(one_line).collect();
    if !references.is_empty() {
        m = m.references(references.join(" "));
    }
    m.singlepart(SinglePart::plain(text.to_string())).map_err(|e| e.to_string())
}

// ---- reading ------------------------------------------------------------

fn iso(seconds: i64) -> String {
    jiff::Timestamp::from_second(seconds).map(|t| t.strftime("%Y-%m-%dT%H:%M:%S.000Z").to_string()).unwrap_or_default()
}

fn people(a: Option<&Address>) -> Vec<Value> {
    a.into_iter().flat_map(|a| a.iter()).map(|p| json!({ "name": p.name().unwrap_or_default(), "address": p.address().unwrap_or_default() })).collect()
}

/// `<a@b> <c@d>`: the parser takes the brackets off
fn ids(v: &HeaderValue) -> Vec<String> {
    v.as_text_list().into_iter().flatten().map(|id| format!("<{id}>")).collect()
}

/// List-Id as it is in the message, on one line: `C++ <cpp.example.org>`
fn list_id(raw: &[u8]) -> String {
    static LIST: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"(?im)^list-id:([^\r\n]*(?:\r?\n[ \t][^\r\n]*)*)").unwrap());
    static BODY: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"\r?\n\r?\n").unwrap());
    let headers = &raw[..BODY.find(raw).map_or(raw.len(), |m| m.start())];
    LIST.captures(headers).map(|m| String::from_utf8_lossy(&m[1]).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

/// A message without anything in it. (One without even a first part would make
/// the parser fall over.)
fn nothing<'a>() -> mail_parser::Message<'a> {
    mail_parser::Message { parts: vec![Default::default()], ..Default::default() }
}

/// Who, when and what about
fn header_of(raw: &[u8]) -> Value {
    let parsed = MessageParser::default().parse_headers(raw).unwrap_or_else(nothing);
    json!({
        "subject": parsed.subject().unwrap_or_default(),
        "date": parsed.date().map(|d| iso(d.to_timestamp())).unwrap_or_default(),
        "from": people(parsed.from()), "to": people(parsed.to()), "cc": people(parsed.cc()),
        "messageId": parsed.message_id().map(|id| format!("<{id}>")).unwrap_or_default(),
        "inReplyTo": ids(parsed.in_reply_to()).first().cloned().unwrap_or_default(),
        "references": ids(parsed.references()),
        "listId": list_id(raw),
    })
}

/// All of a message, for reading
fn shown(raw: &[u8]) -> Value {
    static PATCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^diff --git |^---\s*\n.*\|\s+[0-9]+").unwrap());
    let mut mail = header_of(raw);
    let parsed = MessageParser::default().parse(raw).unwrap_or_else(nothing);
    // (HTML is made into text, if that's all there is)
    let text: Vec<String> = (0..parsed.text_body_count()).filter_map(|i| parsed.body_text(i)).map(|t| t.replace("\r\n", "\n")).collect();
    let text = text.join("\n");
    let attachments: Vec<_> = parsed.attachments().map(|a| {
        let of = a.content_type().map_or("application/octet-stream".into(), |t| format!("{}/{}", t.ctype(), t.subtype().unwrap_or("octet-stream")));
        json!({ "filename": a.attachment_name(), "size": a.contents().len(), "contentType": of })
    }).collect();
    mail["replyTo"] = people(parsed.reply_to()).into();
    mail["isPatch"] = PATCH.is_match(&text).into();
    mail["text"] = text.into();
    mail["attachments"] = attachments.into();
    mail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_to_read() {
        let raw = "From: =?utf-8?B?0JjQstCw0L0=?= <ivan@example.org>\r\nTo: \"Doe, Jo\" <jo@example.org>, b@example.org\r\nSubject: =?utf-8?Q?caf=C3=A9?=\r\n =?utf-8?Q?_two?=\r\nDate: Tue, 20 Oct 2026 11:00:00 +0200\r\nMessage-ID: <x@y>\r\nIn-Reply-To: <a@b>\r\nReferences: <a@b>\r\n <c@d>\r\nList-Id: C++ people\r\n <cpp.example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=X\r\n\r\n--X\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nh=C3=A9llo\r\n---\r\n a.c | 2 +-\r\n--X\r\nContent-Type: text/x-csrc; name=a.c\r\nContent-Disposition: attachment; filename=a.c\r\n\r\nint x;\r\n--X--\r\n";
        let m = shown(raw.as_bytes());
        assert_eq!(m["from"], json!([{ "name": "Иван", "address": "ivan@example.org" }]));
        assert_eq!((m["to"][0]["name"].as_str(), m["to"][1]["address"].as_str()), (Some("Doe, Jo"), Some("b@example.org")));
        assert_eq!((m["subject"].as_str(), m["date"].as_str()), (Some("café two"), Some("2026-10-20T09:00:00.000Z")));
        assert_eq!((&m["messageId"], &m["inReplyTo"], &m["references"]), (&json!("<x@y>"), &json!("<a@b>"), &json!(["<a@b>", "<c@d>"])));
        assert_eq!(m["listId"], "C++ people <cpp.example.org>");
        assert!(m["text"].as_str().unwrap().starts_with("héllo\n---\n a.c") && m["isPatch"] == true, "{m}");
        assert_eq!(m["attachments"], json!([{ "filename": "a.c", "size": 6, "contentType": "text/x-csrc" }]));
        let html = shown(b"Subject: x\r\nContent-Type: text/html\r\n\r\n<p>one<br>two &amp; three</p>");
        assert!(html["text"].as_str().unwrap().contains("two & three") && html["date"] == "", "{html}");
        shown(b"");
    }

    #[test]
    fn a_message_to_send() {
        let m = compose("Jo Ü <jo@example.org>".parse().unwrap(), "Bob <bob@x.org>, c@x.org,", "", "Re: hi\r\nBcc: evil@x.org", "> a\n\nсамый long\n", "<a@b>", &json!(["<a@b>", "<c@d>"]), "<id@example.org>").unwrap();
        assert_eq!(m.envelope().to().len(), 2, "a line break in the subject adds nobody");
        let raw = m.formatted();
        let text = String::from_utf8(raw.clone()).unwrap();
        for has in ["In-Reply-To: <a@b>\r\n", "References: <a@b> <c@d>\r\n", "Message-ID: <id@example.org>\r\n", "User-Agent: MHDE\r\n", "text/plain; charset=utf-8"] {
            assert!(text.contains(has), "{has} in {text}");
        }
        assert_eq!(shown(&raw)["text"], "> a\n\nсамый long\n");
        assert!(compose("jo@x.org".parse().unwrap(), "nobody", "", "", "", "", &Value::Null, "<i@d>").is_err());
        assert!(!message_id("jo@example.org").unwrap().contains(' ') && message_id("jo@example.org").unwrap().ends_with("@example.org>"));
    }

    /// One question straight after another, each while the wait for new mail is
    /// starting, going on, or just told to make way
    #[tokio::test]
    async fn waiting_for_mail_makes_way_for_questions() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (r, mut w) = l.accept().await.unwrap().0.into_split();
            let mut lines = BufReader::new(r).lines();
            w.write_all(b"* OK hello\r\n").await.unwrap();
            let mut idling = None;
            while let Some(line) = lines.next_line().await.unwrap() {
                let answer = match (idling.take(), line.split_once(' ')) {
                    // it only knows DONE while it's idling, as a real one
                    (Some(tag), None) if line == "DONE" => format!("{tag} OK done\r\n"),
                    (None, Some((tag, "IDLE"))) => {
                        idling = Some(tag.to_string());
                        "+ idling\r\n".into()
                    }
                    (None, Some((tag, "CAPABILITY"))) => format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK done\r\n"),
                    (None, Some((tag, c))) if c.starts_with("SELECT") => format!("* 1 EXISTS\r\n{tag} OK done\r\n"),
                    (None, Some((tag, _))) => format!("{tag} OK done\r\n"),
                    _ => return,
                };
                w.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let mail = Mail::new(Arc::new(Config::usual()), Arc::new(Windows::default()));
        *mail.imap.lock().await = Some(Imap::connect("127.0.0.1", port, false, "jo", "x").await.unwrap());
        for i in 0..200u64 {
            let asked = timeout(Duration::from_secs(5), mail.ask(Some("INBOX"), &|_| "NOOP".into())).await;
            asked.expect("no answer").unwrap();
            if i % 10 == 0 {
                tokio::time::sleep(Duration::from_millis(i / 40)).await;
            }
        }
        mail.disconnect().await;
    }
}
