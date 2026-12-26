//! IRC (WeeChat-style): buffers down the left, the chat, nicks on the right.
//! The connection lives in the backend, so it stays up while you work.

use std::cell::RefCell;

use js_sys::Date;
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement, KeyboardEvent};

use crate::app::{self, Status, Tab};
use crate::dom::{El, button, div, el, later, link, span};

const SERVER: &str = "(server)";
/// Lines kept of each buffer
const MOST: usize = 2000;

#[derive(Default)]
struct Buffer {
    name: String,
    /// server, channel or query
    kind: String,
    lines: Vec<Value>,
    users: Vec<String>,
    topic: String,
    unread: usize,
    mention: bool,
}

struct Page {
    buffers: El,
    topic: El,
    lines: El,
    users: El,
    input: El,
    connect: El,
    state: El,
}

struct Irc {
    status: Value,
    buffers: Vec<Buffer>,
    current: String,
    page: Option<Page>,
    /// What you've sent, newest first, and where Up has taken you in it
    history: Vec<String>,
    back: Option<usize>,
}
thread_local!(static IRC: RefCell<Irc> = RefCell::new(Irc { status: json!({ "state": "disconnected" }), buffers: vec![], current: SERVER.into(), page: None, history: vec![], back: None }));

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").into()
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn kind_of(buffer: &str) -> &'static str {
    match buffer {
        SERVER => "server",
        b if b.starts_with(['#', '&']) => "channel",
        _ => "query",
    }
}

fn colour(nick: &str) -> String {
    let x = nick.chars().fold(0u32, |x, ch| x.wrapping_mul(33).wrapping_add(u32::from(ch.encode_utf16(&mut [0; 2])[0])));
    format!("color: var(--nick-{})", x % 8)
}

/// Your nick, as a word of its own
fn names(line: &str, nick: &str) -> bool {
    let (line, nick) = (line.to_lowercase(), nick.to_lowercase());
    let letter = |c: char| c.is_alphanumeric() || c == '_';
    !nick.is_empty() && line.match_indices(&nick).any(|(i, _)| !line[..i].ends_with(letter) && !line[i + nick.len()..].starts_with(letter))
}

/// A line's pieces, and which of them are links
fn links(mut rest: &str) -> Vec<(&str, bool)> {
    let mut out = vec![];
    while let Some(start) = ["http://", "https://"].iter().filter_map(|p| rest.find(p)).min() {
        let end = rest[start..].find(|c: char| c.is_whitespace() || "<>\"".contains(c)).map_or(rest.len(), |n| start + n);
        out.extend([(&rest[..start], false), (&rest[start..end], true)]);
        rest = &rest[end..];
    }
    out.push((rest, false));
    out.retain(|p| !p.0.is_empty());
    out
}

fn line(l: &Value, me: &str) -> El {
    let (kind, nick, said) = (text(l, "kind"), text(l, "nick"), text(l, "text"));
    let mine = l["self"] == true;
    let who = match kind.as_str() {
        "msg" => span("nick", &format!("<{nick}>")).attr("style", &if mine { "color: var(--accent)".into() } else { colour(&nick) }),
        "action" => span("nick", &format!("* {nick}")).attr("style", &colour(&nick)),
        "notice" => span("nick", &format!("-{nick}-")),
        "join" => span("nick sys", "-->"),
        "part" => span("nick sys", "<--"),
        "error" => span("nick sys", "!!!"),
        _ => span("nick sys", "--"),
    };
    // links clickable; everything else plain text
    let words = span("text", "");
    for (part, is_link) in links(&said) {
        if is_link { words.add(link("", part, part)) } else { words.add(part) }
    }
    let when = Date::new(&l["time"].as_str().map_or_else(|| JsValue::from(l["time"].as_f64().unwrap_or(0.0)), JsValue::from));
    let mention = !mine && kind == "msg" && names(&said, me);
    let class = format!("irc-line k-{kind}{}", if mention { " mention" } else { "" });
    div(&class).kid((span("ts", &format!("{:02}:{:02}", when.get_hours(), when.get_minutes())), who, words))
}

impl Irc {
    fn state(&self) -> &str {
        self.status["state"].as_str().unwrap_or("disconnected")
    }
    fn me(&self) -> String {
        text(&self.status, "nick")
    }
    fn at(&mut self, name: &str) -> Option<&mut Buffer> {
        self.buffers.iter_mut().find(|b| same(&b.name, name))
    }
    fn here(&self) -> Option<&Buffer> {
        self.buffers.iter().find(|b| same(&b.name, &self.current))
    }

    fn says(&self) -> String {
        let server = text(&self.status, "server");
        match self.state() {
            "connected" => format!("Connected to {server} as {}", self.me()),
            "connecting" => format!("Connecting to {server}..."),
            "reconnecting" => "Reconnecting...".into(),
            _ => "Not connected".into(),
        }
    }

    fn draw_buffers(&self) {
        let Some(page) = &self.page else { return };
        page.buffers.clear();
        let mut list: Vec<&Buffer> = self.buffers.iter().collect();
        list.sort_by_key(|b| (b.kind != "server", b.name.to_lowercase()));
        for b in list {
            let here = if same(&b.name, &self.current) { " active" } else { "" };
            let news = if b.mention { " mention" } else if b.unread > 0 { " unread" } else { "" };
            let name = b.name.clone();
            let row = el("button").attr("type", "button").class(&format!("irc-buf{here}{news}")).click(move || select(&name));
            row.add((if b.kind == "server" { "server" } else { &b.name }, (b.unread > 0).then(|| span("count", &format!(" {}", b.unread)))));
            page.buffers.add(row);
        }
    }

    fn draw_users(&self) {
        let Some(page) = &self.page else { return };
        page.users.clear();
        let channel = self.here().filter(|b| b.kind == "channel");
        page.users.set_hidden(channel.is_none());
        let Some(b) = channel else { return };
        page.users.add(div("muted small").kid(format!("{} nicks", b.users.len())));
        for u in &b.users {
            let nick = u.clone();
            page.users.add(button("irc-user", u).attr("style", &colour(u)).tip(&format!("Talk to {u} privately")).click(move || {
                let (nick, buffer) = (nick.clone(), IRC.with_borrow(|i| i.current.clone()));
                spawn_local(async move {
                    match app::call("irc.send", json!({ "buffer": buffer, "text": format!("/query {nick}") })).await {
                        Ok(_) => select(&nick),
                        Err(e) => app::toast(&e, "error", 6000),
                    }
                });
            }));
        }
    }

    /// The status line, the tab's title and the Connect button
    fn draw_state(&self) {
        let unread: usize = self.buffers.iter().map(|b| b.unread).sum();
        let mention = self.buffers.iter().any(|b| b.mention);
        let news = |at: &str, n: String| if mention { at.to_string() } else if unread > 0 { n } else { String::new() };
        let badge = if self.state() == "disconnected" { String::new() } else { format!("IRC{}", news(" @", format!(" {unread}"))) };
        app::status("irc", &badge, Status { order: 60, title: &self.says(), class: if mention { "bad" } else { "" }, click: Some("irc.open"), ..Default::default() });
        app::set_title("irc", &format!("IRC{}", news(" (@)", format!(" ({unread})"))));
        if let Some(page) = &self.page {
            page.connect.set_text_content(Some(if self.state() == "disconnected" { "Connect" } else { "Disconnect" }));
            page.state.set_text_content(Some(&self.says()));
            if self.current == SERVER {
                page.topic.set_text_content(Some(&self.says()));
            }
        }
    }

    fn select(&mut self, name: &str) {
        self.current = name.into();
        if let Some(b) = self.at(name) {
            (b.unread, b.mention) = (0, false);
        }
        self.draw_state();
        self.draw_buffers();
        self.draw_users();
        let Some(page) = &self.page else { return };
        page.lines.clear();
        let topic = self.here().filter(|b| !b.topic.is_empty()).map(|b| b.topic.clone());
        if let Some(b) = self.here() {
            page.lines.add(b.lines.iter().map(|l| line(l, &self.me())).collect::<Vec<_>>());
        }
        page.topic.set_text_content(Some(&topic.unwrap_or_else(|| if name == SERVER { self.says() } else { name.into() })));
        page.lines.set_scroll_top(page.lines.scroll_height());
    }

    fn hear(&mut self, buffer: &str, l: Value) {
        if self.at(buffer).is_none() {
            self.buffers.push(Buffer { name: buffer.into(), kind: kind_of(buffer).into(), ..Default::default() });
            self.draw_buffers();
        }
        let (me, kind, said) = (self.me(), text(&l, "kind"), text(&l, "text"));
        let shown = same(buffer, &self.current) && app::active_tab().as_deref() == Some("irc");
        if let Some(page) = self.page.as_ref().filter(|_| shown) {
            let at_end = page.lines.scroll_top() + page.lines.client_height() >= page.lines.scroll_height() - 30;
            page.lines.add(line(&l, &me));
            if at_end {
                page.lines.set_scroll_top(page.lines.scroll_height());
            }
        }
        let news = !shown && l["self"] != true && ["msg", "action", "notice"].contains(&&*kind);
        let Some(b) = self.at(buffer) else { return };
        b.lines.push(l);
        if b.lines.len() > MOST {
            b.lines.remove(0);
        }
        if kind == "topic" {
            b.topic = said.strip_prefix("Topic: ").unwrap_or(&said).into();
        }
        if news {
            b.unread += 1;
            b.mention |= b.kind == "query" || names(&said, &me);
            self.draw_buffers();
            self.draw_state();
        }
    }
}

/// Goes to a buffer, ready to type
fn select(name: &str) {
    let input = IRC.with_borrow_mut(|i| {
        i.select(name);
        i.page.as_ref().map(|p| p.input.clone())
    });
    if let Some(input) = input {
        let _ = input.focus();
    }
}

async fn send(input: HtmlInputElement) {
    let said = input.value();
    if said.trim().is_empty() {
        return;
    }
    input.set_value("");
    let buffer = IRC.with_borrow_mut(|i| {
        i.history.insert(0, said.clone());
        i.back = None;
        i.current.clone()
    });
    if let Err(e) = app::call("irc.send", json!({ "buffer": buffer, "text": said })).await {
        app::toast(&e, "error", 6000);
        return input.set_value(&said);
    }
    let mut words = said.split_whitespace();
    let command = words.next().unwrap_or("").to_lowercase();
    if ["/join", "/j", "/query", "/msg"].contains(&&*command) {
        if let Some(to) = words.next().map(String::from) {
            later(300, move || select(&to));
        }
    } else if command == "/close" {
        IRC.with_borrow_mut(|i| i.buffers.retain(|b| !same(&b.name, &buffer)));
        select(SERVER);
    }
}

/// "al" -> "alice: " at the start of a line, "alice " later in it
fn completed(before: &str, users: &[String]) -> Option<String> {
    let start = before.rfind(char::is_whitespace).map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
    let word = before[start..].to_lowercase();
    let nick = users.iter().find(|u| !word.is_empty() && u.to_lowercase().starts_with(&word))?;
    Some(format!("{}{nick}{}", &before[..start], if start == 0 { ": " } else { " " }))
}

fn key(e: &KeyboardEvent, input: &HtmlInputElement) {
    match e.key().as_str() {
        "Enter" => spawn_local(send(input.clone())),
        "Tab" => {
            let units: Vec<u16> = input.value().encode_utf16().collect();
            let at = input.selection_start().ok().flatten().map_or(units.len(), |n| (n as usize).min(units.len()));
            let before = String::from_utf16_lossy(&units[..at]);
            if let Some(now) = IRC.with_borrow(|i| completed(&before, i.here().map_or(&[], |b| &b.users))) {
                input.set_value(&format!("{now}{}", String::from_utf16_lossy(&units[at..])));
                let end = now.encode_utf16().count() as u32;
                let _ = input.set_selection_range(end, end);
            }
        }
        k @ ("ArrowUp" | "ArrowDown") => IRC.with_borrow_mut(|i| {
            let last = i.history.len().checked_sub(1);
            i.back = if k == "ArrowUp" { last.map(|last| i.back.map_or(0, |n| (n + 1).min(last))) } else { i.back.and_then(|n| n.checked_sub(1)) };
            input.set_value(i.back.map_or("", |n| &i.history[n]));
        }),
        n if e.alt_key() && n.len() == 1 && ("1"..="9").contains(&n) => {
            let list = IRC.with_borrow(|i| i.page.as_ref().map(|p| p.buffers.children()));
            if let Some(b) = list.and_then(|l| l.item(u32::from(n.as_bytes()[0] - b'1'))) {
                b.unchecked_ref::<HtmlElement>().click();
            }
        }
        _ => return,
    }
    e.prevent_default();
}

fn build(tab: &El) {
    let input = el("input").class("field irc-input").attr("type", "text").attr("spellcheck", "true").attr("placeholder", "Message, or /join #channel  /msg nick text  /me  /nick  /whois  /ns identify").attr("aria-label", "Message");
    let field: HtmlInputElement = input.is();
    let connect = button("btn", "Connect").click(|| {
        let off = IRC.with_borrow(|i| i.state() == "disconnected");
        spawn_local(async move {
            if let Err(e) = app::call(if off { "irc.connect" } else { "irc.disconnect" }, json!({})).await {
                app::toast(&e, "error", 8000);
            }
        });
    });
    let page = Page {
        buffers: el("nav").class("irc-bufs").attr("aria-label", "Buffers"),
        topic: div("irc-topic"),
        lines: div("irc-lines").attr("role", "log").attr("aria-live", "polite"),
        users: div("irc-users").attr("aria-label", "Nicks"),
        input: input.on("keydown", move |e: KeyboardEvent| key(&e, &field)),
        connect,
        state: span("muted", ""),
    };
    tab.add(div("irc").kid((
        div("toolbar").kid((&page.connect, &page.state, span("grow", ""), span("muted small", "Alt+1..9 switch buffer · Tab completes nicks"))),
        div("irc-main").kid((&page.buffers, div("irc-centre").kid((&page.topic, &page.lines, &page.input)), &page.users)),
    )));
    IRC.with_borrow_mut(|i| i.page = Some(page));
}

fn users(d: &Value) -> Vec<String> {
    d.as_array().into_iter().flatten().filter_map(|u| Some(u.as_str()?.into())).collect()
}

pub fn init() {
    app::on("irc.status", |s| {
        IRC.with_borrow_mut(|i| {
            i.status = s;
            i.draw_state();
        });
    });
    app::on("irc.buffers", |list| {
        let list = list.as_array().cloned().unwrap_or_default();
        IRC.with_borrow_mut(|i| {
            i.buffers.retain(|b| list.iter().any(|x| same(&text(x, "name"), &b.name)));
            for x in &list {
                if i.at(&text(x, "name")).is_none() {
                    i.buffers.push(Buffer { name: text(x, "name"), kind: text(x, "type"), topic: text(x, "topic"), ..Default::default() });
                }
            }
            i.draw_buffers();
        });
    });
    app::on("irc.users", |d| {
        IRC.with_borrow_mut(|i| {
            let name = text(&d, "buffer");
            if let Some(b) = i.at(&name) {
                b.users = users(&d["users"]);
            }
            if same(&name, &i.current) {
                i.draw_users();
            }
        });
    });
    app::on("irc.line", |d| IRC.with_borrow_mut(|i| i.hear(&text(&d, "buffer"), d["line"].clone())));
    app::command("irc.open", "IRC", &["Ctrl+Shift+L"], false, || async {
        let go = || {
            let now = IRC.with_borrow(|i| i.current.clone());
            select(&now);
        };
        app::open_tab(Tab { id: "irc", kind: "irc", title: "IRC", again: Some("irc.open") }, |tab| build(&tab), go);
        Ok(())
    });
    app::command("irc.connect", "Connect to IRC", &[], false, || async { app::call("irc.connect", json!({})).await.map(drop) });
    // the connection may be older than this window
    spawn_local(async {
        let Ok(now) = app::call("irc.state", json!({})).await else { return };
        IRC.with_borrow_mut(|i| {
            i.status = now["status"].clone();
            for b in now["buffers"].as_array().into_iter().flatten() {
                let lines = b["lines"].as_array().cloned().unwrap_or_default();
                i.buffers.retain(|x| !same(&x.name, &text(b, "name")));
                i.buffers.push(Buffer { name: text(b, "name"), kind: text(b, "type"), topic: text(b, "topic"), users: users(&b["users"]), lines, ..Default::default() });
            }
            i.draw_state();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_you_are_named() {
        assert!(names("hi Bob!", "bob") && names("bob: look", "bob") && names("éa, bob", "BOB"));
        assert!(!names("bobby", "bob") && !names("kebob", "bob") && !names("hello", ""));
    }

    #[test]
    fn links_in_a_line() {
        assert_eq!(links("see https://a.b/c, <http://x> ok"), [("see ", false), ("https://a.b/c,", true), (" <", false), ("http://x", true), ("> ok", false)]);
        assert_eq!(links("nothing"), [("nothing", false)]);
    }

    #[test]
    fn nicks() {
        let users = ["alice".to_string(), "Bob".into()];
        assert_eq!(completed("al", &users).as_deref(), Some("alice: "));
        assert_eq!(completed("hi b", &users).as_deref(), Some("hi Bob "));
        assert_eq!((completed("hi ", &users), completed("zed", &users)), (None, None));
    }
}
