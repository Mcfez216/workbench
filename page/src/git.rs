//! Git: what changed, staging by file or by hunk (git add -p, by clicking),
//! commits (Signed-off-by if you want it), branches, the log, and format-patch.

use std::cell::{Cell, RefCell};
use std::fmt::Write;

use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent, MouseEvent};

use crate::app::{self, Choice, Close, Dialog, Status, Tab, s};
use crate::dom::{El, button, div, el, later, on_window, p, span};
use crate::syntax::escape;

/// The sidebar's parts, once you've looked at it
#[derive(Clone)]
struct Side {
    list: El,
    commit: El,
    message: El,
    signoff: El,
    amend: El,
}
#[derive(Default)]
struct Git {
    /// The top of the repository you're in
    repo: RefCell<Option<String>>,
    status: RefCell<Value>,
    side: RefCell<Option<Side>>,
    turn: Cell<u32>,
    soon: Cell<u32>,
}
thread_local! {
    static GIT: &'static Git = Box::leak(Box::default());
}
fn git() -> &'static Git {
    GIT.with(|g| *g)
}
fn repo() -> String {
    git().repo.borrow().clone().unwrap_or_default()
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn error(e: String) {
    app::toast(&e, "error", 8000);
}

/// Does it, then looks again
fn change(method: &'static str, more: Value) {
    spawn_local(async move {
        changed(method, more).await;
    });
}
async fn changed(method: &str, more: Value) {
    let mut params = json!({ "cwd": repo() });
    if let (Some(to), Value::Object(more)) = (params.as_object_mut(), more) {
        to.extend(more);
    }
    app::call(method, params).await.map(drop).unwrap_or_else(error);
    refresh().await;
}

// ---- the sidebar

async fn refresh() {
    let g = git();
    let turn = g.turn.get() + 1;
    g.turn.set(turn);
    let from = app::active_tab().and_then(|t| Some(t.strip_prefix("file:")?.rsplit_once('/')?.0.to_string())).or_else(app::workspace);
    if let Some(from) = from
        && let Ok(r) = app::call("git.root", json!({ "cwd": from })).await
        && let Some(root) = r["root"].as_str()
        && g.turn.get() == turn
    {
        *g.repo.borrow_mut() = Some(root.into());
    }
    let there = g.repo.borrow().is_some();
    let now = if there { Some(app::call("git.status", json!({ "cwd": repo() })).await) } else { None };
    if g.turn.get() != turn {
        return; // a newer one is at it
    }
    if let Some(Ok(now)) = &now {
        *g.status.borrow_mut() = now.clone();
        tell_status(now);
    }
    let Some(side) = g.side.borrow().clone() else { return };
    side.list.clear();
    let _ = side.commit.toggle_attribute_with_force("hidden", !matches!(now, Some(Ok(_))));
    match now {
        None => {
            let here = button("btn", "git init here").click(|| {
                spawn_local(async {
                    app::call("git.init", json!({ "cwd": app::workspace() })).await.map(drop).unwrap_or_else(error);
                    refresh().await;
                });
            });
            side.list.add((p("This folder is not a git repository.").class("muted pad"), div("pad").kid(here)));
            app::status("git", "", Status::default());
        }
        Some(Err(e)) => side.list.add(p(&e).class("pad")),
        Some(Ok(now)) => draw(&side.list, &now),
    }
}

fn tell_status(st: &Value) {
    let (staged, changed, new) = (list(&st["staged"]).len(), list(&st["unstaged"]).len(), list(&st["untracked"]).len());
    let n = staged + changed + new;
    let text = format!("git:{}{}", text(st, "branch"), if n > 0 { format!(" +{n}") } else { String::new() });
    app::status("git", &text, Status { order: 40, title: &format!("{}\n{staged} staged, {changed} changed, {new} untracked", repo()), click: Some("git.show"), ..Status::default() });
}

fn tool(label: &str, tip: &str, f: impl FnMut() + 'static) -> El {
    el("button").attr("type", "button").tip(tip).kid(label).click(f)
}

fn draw(to: &El, st: &Value) {
    let branch = text(st, "branch");
    let far = |k: &str, sign: &str| st[k].as_u64().filter(|n| *n > 0).map_or(String::new(), |n| format!(" {sign}{n}"));
    let far = span("muted", &format!("{}{}", far("ahead", "↑"), far("behind", "↓")));
    let name = button("linkish", &format!("branch: {branch}")).tip("Switch or create a branch").on("click", |e: MouseEvent| {
        use wasm_bindgen::JsCast;
        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
            let r = b.get_bounding_client_rect();
            spawn_local(branches(r.left() as i32, r.bottom() as i32));
        }
    });
    let tools = span("side-tools", "").kid((tool("Log", "Log", open_log), tool("↻", "Refresh", || spawn_local(refresh()))));
    to.add((div("side-title").kid((name, far, tools)), div("muted pad path").tip(&repo()).kid(app::path_text(&repo()).as_str())));

    section(to, "Conflicts", list(&st["conflicted"]), "unstaged");
    section(to, "Staged", list(&st["staged"]), "staged");
    section(to, "Changes", list(&st["unstaged"]), "unstaged");
    section(to, "Untracked", list(&st["untracked"]), "untracked");
    // CMake's build/ and clangd's .cache/ are made by tools, not by you
    let noise: Vec<&'static str> = ["build/", ".cache/"].into_iter().filter(|n| list(&st["untracked"]).iter().any(|u| text(u, "path").starts_with(n))).collect();
    if !noise.is_empty() {
        let label = format!("Ignore {} (.gitignore)", noise.join(" and "));
        let b = button("btn small", &label).tip("They are made by CMake and clangd; they don't belong in git");
        to.add(div("pad").kid(b.click(move || {
            let noise = noise.clone();
            spawn_local(async move { ignore(&noise).await.unwrap_or_else(error) });
        })));
    }
    if ["conflicted", "staged", "unstaged", "untracked"].iter().all(|k| list(&st[*k]).is_empty()) {
        to.add(p("Nothing to commit, working tree clean.").class("muted pad"));
    }
}

fn section(to: &El, title: &str, items: &[Value], kind: &'static str) {
    if items.is_empty() {
        return;
    }
    let staged = kind == "staged";
    let method = if staged { "git.unstage" } else { "git.stage" };
    let (sign, word) = if staged { ("−", "Unstage") } else { ("+", "Stage") };
    let paths: Vec<String> = items.iter().map(|i| text(i, "path").into()).collect();
    let all = button("mini", &format!("{sign}all")).tip(&format!("{word} all")).click(move || change(method, json!({ "paths": paths })));
    let ul = el("ul").class("git-files");
    for i in items {
        let path = text(i, "path").to_string();
        let code = if kind == "untracked" { "?" } else { text(i, "code") };
        let what = match code {
            "M" => "modified",
            "A" => "added",
            "D" => "deleted",
            "R" => "renamed",
            "C" => "copied",
            "T" => "type changed",
            "U" => "unmerged",
            _ => "new file",
        };
        let row = button("git-file", "").tip(&format!("{path} ({what})")).kid((span(&format!("gcode g-{}", if code == "?" { "u" } else { code }), code), span("name", &path)));
        let (one, two, three) = (path.clone(), path.clone(), path.clone());
        let row = row.click(move || open_diff(&one, staged)).on("contextmenu", move |e: MouseEvent| {
            e.prevent_default();
            let (a, b, c) = (two.clone(), two.clone(), two.clone());
            let mut menu = vec![Choice::new("Show changes", "", move || open_diff(&a, staged)), Choice::new("Open file", "", move || app::go_to(&format!("{}/{b}", repo()), None))];
            if kind == "unstaged" {
                menu.push(Choice::new("Discard changes...", "", move || spawn_local(discard(c.clone()))));
            }
            app::popup_menu(menu, e.client_x(), e.client_y());
        });
        let act = button("mini", sign).tip(word).click(move || change(method, json!({ "paths": [three] })));
        ul.add(el("li").kid((row, act)));
    }
    to.add((div("git-head").kid((span("", &format!("{title} ({})", items.len())), all)), ul));
}

async fn ignore(noise: &[&str]) -> Result<(), String> {
    let file = format!("{}/.gitignore", repo());
    // there may be none yet
    let old = app::call("files.read", json!({ "file": file })).await.map_or(String::new(), |r| text(&r, "text").into());
    let add: Vec<&str> = noise.iter().copied().filter(|n| !old.lines().any(|l| l == *n)).collect();
    let gap = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
    app::call("files.write", json!({ "file": file, "text": format!("{old}{gap}{}\n", add.join("\n")) })).await?;
    app::toast(&format!("Added {} to .gitignore", add.join(" ")), "ok", 3500);
    refresh().await;
    Ok(())
}

async fn discard(path: String) {
    let sure = p(&format!("Throw away your changes to {path}? This can't be undone."));
    if app::ask("Discard changes", "", sure, &[("Cancel", ""), ("Discard", "yes")]).await.as_deref() == Some("yes") {
        changed("git.discard", json!({ "paths": [path] })).await;
    }
}

async fn branches(x: i32, y: i32) {
    let all = match app::call("git.branches", json!({ "cwd": repo() })).await {
        Ok(all) => all,
        Err(e) => return error(e),
    };
    let new = Choice::new("New branch...", "", || {
        spawn_local(async {
            let name = app::prompt("New branch", "Branch name", "", "fix-typo-in-foo", "Starts from where you are now and switches to it").await;
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                changed("git.switch", json!({ "name": name.trim(), "create": true })).await;
            }
        });
    });
    let mut menu = vec![new, Choice::line()];
    for b in list(&all).iter().filter(|b| !text(b, "name").contains("HEAD")).take(30) {
        let (name, now) = (text(b, "name").to_string(), b["current"] == true);
        menu.push(Choice::new(&format!("{} {name}", if now { "●" } else { " " }), text(b, "hash"), move || {
            if !now {
                change("git.switch", json!({ "name": name.strip_prefix("origin/").unwrap_or(&name) }));
            }
        }));
    }
    app::popup_menu(menu, x, y);
}

// ---- committing

/// What the lines under the message say, and whether something's off
fn advice(message: &str) -> (String, bool) {
    let lines: Vec<&str> = message.split('\n').collect();
    let long = |l: &str| l.chars().count() > 72;
    let subject = lines[0].chars().count();
    let gap = lines.get(1).is_some_and(|l| !l.is_empty());
    let over = lines.iter().skip(1).position(|l| long(l)).map(|n| n + 2);
    let mut said = format!("subject {subject}/72");
    if gap {
        said += " · leave line 2 blank";
    }
    if let Some(n) = over {
        let _ = write!(said, " · line {n} is over 72");
    }
    (said, subject > 72 || gap || over.is_some())
}

fn commit_box() -> Side {
    let message = el("textarea").class("field mono commit-msg").attr("rows", "7").attr("spellcheck", "true").attr("aria-label", "Commit message");
    let message = message.attr("placeholder", "subsystem: short summary in the imperative\n\nWhy this change is needed, wrapped at 72 columns.");
    let ruler = div("muted small");
    let (m, r) = (message.is::<HtmlTextAreaElement>(), ruler.clone());
    let check = move || {
        let (said, bad) = advice(&m.value());
        r.set_text_content(Some(&said));
        let _ = r.class_list().toggle_with_force("warn", bad);
    };
    check();
    let message = message.on("input", move |_: Event| check()).on("keydown", |e: KeyboardEvent| {
        if e.key() == "Enter" && e.ctrl_key() {
            e.prevent_default();
            spawn_local(commit());
        }
    });
    let tick = || el("input").attr("type", "checkbox");
    let (signoff, amend) = (tick(), tick());
    let row = div("row").kid((button("btn primary", "Commit").tip("Ctrl+Enter").click(|| spawn_local(commit())), button("btn", "Format patch...").click(|| spawn_local(format_patch()))));
    let commit = div("git-commit pad").kid((&message, ruler, el("label").class("check").kid((&signoff, " Signed-off-by (-s)")), el("label").class("check").kid((&amend, " Amend the last commit")), row));
    Side { list: div("git-list"), commit: commit.attr("hidden", ""), message, signoff, amend }
}

async fn commit() {
    let Some(side) = git().side.borrow().clone() else { return };
    let (message, on) = (side.message.is::<HtmlTextAreaElement>(), |b: &El| b.is::<HtmlInputElement>().checked());
    match app::call("git.commit", json!({ "cwd": repo(), "message": message.value(), "signoff": on(&side.signoff), "amend": on(&side.amend) })).await {
        Ok(r) => {
            message.set_value("");
            let _ = message.dispatch_event(&Event::new("input").expect("an event"));
            side.amend.is::<HtmlInputElement>().set_checked(false);
            app::toast(text(&r, "output").lines().next().unwrap_or(""), "ok", 5000);
            refresh().await;
            show_log().await;
        }
        Err(e) => error(e),
    }
}

// ---- diffs

#[derive(Debug, PartialEq)]
struct Hunk<'a> {
    head: &'a str,
    lines: Vec<&'a str>,
}
#[derive(Debug, PartialEq)]
struct File<'a> {
    header: Vec<&'a str>,
    hunks: Vec<Hunk<'a>>,
}
impl File<'_> {
    /// As git apply wants one of its hunks
    fn patch(&self, h: &Hunk) -> String {
        [&self.header[..], &[h.head], &h.lines, &[""]].concat().join("\n")
    }
}
fn files(diff: &str) -> Vec<File<'_>> {
    let mut all: Vec<File> = vec![];
    for line in diff.split('\n') {
        if line.starts_with("diff --git ") {
            all.push(File { header: vec![line], hunks: vec![] });
        } else if let Some(f) = all.last_mut() {
            if line.starts_with("@@") {
                f.hunks.push(Hunk { head: line, lines: vec![] });
            } else if let Some(h) = f.hunks.last_mut() {
                h.lines.push(line);
            } else {
                f.header.push(line);
            }
        }
    }
    for h in all.iter_mut().flat_map(|f| &mut f.hunks) {
        while h.lines.last().is_some_and(|l| l.is_empty()) {
            h.lines.pop();
        }
    }
    all
}

fn lines<'a>(all: impl IntoIterator<Item = &'a str>, class: &str) -> String {
    let mut out = String::new();
    for l in all {
        let kind = match l.as_bytes().first() {
            Some(b'+') => "d-add",
            Some(b'-') => "d-del",
            Some(b'\\') => "d-meta",
            _ if l.starts_with("@@") => "d-hunk",
            _ => "d-ctx",
        };
        let _ = write!(out, "<div class=\"dl {kind} {class}\">");
        escape(&mut out, if l.is_empty() { " " } else { l });
        out += "</div>";
    }
    out
}

fn open_diff(path: &str, staged: bool) {
    let id = format!("git:diff:{}:{path}", if staged { "s" } else { "u" });
    let title = format!("{}: {}", if staged { "Staged" } else { "Diff" }, path.rsplit('/').next().unwrap_or(""));
    // drawn every time it comes to the front
    let (body, inner, path) = (std::rc::Rc::new(RefCell::new(None::<El>)), div("diffview"), path.to_string());
    let (b, shown) = (body.clone(), body);
    app::open_tab(
        Tab { id: &id, kind: "diff", title: &title, again: None },
        move |root| {
            root.add(&inner);
            *b.borrow_mut() = Some(inner);
        },
        move || {
            if let Some(b) = shown.borrow().clone() {
                spawn_local(draw_diff(b, path.clone(), staged));
            }
        },
    );
}

async fn draw_diff(to: El, path: String, staged: bool) {
    let r = app::call("git.diff", json!({ "cwd": repo(), "file": path, "staged": staged })).await;
    to.clear();
    let r = match r {
        Ok(r) => r,
        Err(e) => return to.add(p(&e).class("pad")),
    };
    let (again, one) = (to.clone(), path.clone());
    let after = move |method: &'static str, more: Value| {
        let (to, path) = (again.clone(), one.clone());
        spawn_local(async move {
            changed(method, more).await;
            Box::pin(draw_diff(to, path, staged)).await;
        });
    };
    let (full, one) = (format!("{}/{path}", repo()), path.clone());
    let whole = {
        let after = after.clone();
        button("btn", if staged { "Unstage whole file" } else { "Stage whole file" }).click(move || after(if staged { "git.unstage" } else { "git.stage" }, json!({ "paths": [one] })))
    };
    let title = format!("{} in {path}", if staged { "Staged changes" } else { "Changes not staged yet" });
    to.add(div("toolbar").kid((span("", &title), button("btn", "Open file").click(move || app::go_to(&full, None)), whole)));
    let all = files(text(&r, "text"));
    if all.is_empty() {
        to.add(p(if staged { "Nothing staged in this file." } else { "No unstaged changes in this file." }).class("muted pad"));
    }
    let new = list(&git().status.borrow()["untracked"]).iter().any(|u| text(u, "path") == path);
    for f in &all {
        to.add(div("diff-file").html(&lines(f.header.iter().copied(), "d-meta")));
        for h in &f.hunks {
            let head = div("hunk-head").kid(span("d-hunk", h.head));
            if !new {
                let (patch, after) = (f.patch(h), after.clone());
                head.add(button("mini", if staged { "Unstage hunk" } else { "Stage hunk" }).click(move || after("git.applyHunk", json!({ "patch": patch, "reverse": staged }))));
            }
            let body = div("").html(&lines(h.lines.iter().copied(), ""));
            to.add(div("hunk").kid((head, body)));
        }
    }
}

// ---- the log

thread_local! {
    /// The list, and what you clicked
    static LOG: RefCell<Option<(El, El)>> = const { RefCell::new(None) };
}

fn open_log() {
    if git().repo.borrow().is_none() {
        return app::toast("Not in a git repository", "info", 3500);
    }
    app::open_tab(
        Tab { id: "git:log", kind: "log", title: "Git log", again: None },
        |root| {
            let (list, show) = (div("log-list"), div("log-show").kid(p("Click a commit to see it.").class("muted pad")));
            root.add(div("split").kid((&list, &show)));
            LOG.with(|l| *l.borrow_mut() = Some((list, show)));
        },
        || spawn_local(show_log()),
    );
}

/// As it is now, if it's open
async fn show_log() {
    let Some((to, show)) = LOG.with(|l| l.borrow().clone()).filter(|_| app::is_open("git:log")) else { return };
    let rows = match app::call("git.log", json!({ "cwd": repo() })).await {
        Ok(r) => r,
        Err(e) => return error(e),
    };
    to.clear();
    for r in list(&rows) {
        let hash = text(r, "hash").to_string();
        let row = button("log-row", "").off(hash.is_empty()).kid(span("graph", text(r, "graph")));
        if hash.is_empty() {
            to.add(row);
            continue;
        }
        row.add((span("hash", &hash), " "));
        if !text(r, "refs").is_empty() {
            row.add(span("refs", &format!("{} ", text(r, "refs"))));
        }
        row.add((span("subj", text(r, "subject")), span("muted", &format!(" {}, {}", text(r, "author"), text(r, "when")))));
        let (me, to2, show) = (row.clone(), to.clone(), show.clone());
        to.add(row.click(move || {
            if let Some(old) = to2.find(".sel") {
                let _ = old.class_list().remove_1("sel");
            }
            let _ = me.class_list().add_1("sel");
            let (hash, show) = (hash.clone(), show.clone());
            spawn_local(async move {
                match app::call("git.diff", json!({ "cwd": repo(), "commit": hash })).await {
                    Ok(r) => {
                        show.clear();
                        show.add(div("diffview").html(&lines(text(&r, "text").split('\n'), "")));
                    }
                    Err(e) => error(e),
                }
            });
        }));
    }
}

// ---- format-patch

async fn format_patch() {
    let number = |max: &str| el("input").class("field").attr("type", "number").attr("min", "1").attr("max", max).attr("value", "1").attr("style", "width:6em");
    let (count, version, cover) = (number("50"), number("20"), el("input").attr("type", "checkbox"));
    let body = div("form").kid((
        el("label").kid(("How many commits (from HEAD back) ", &count)),
        el("label").kid(("Version (v2, v3... for a resend) ", &version)),
        el("label").class("check").kid((&cover, " Cover letter (for a series)")),
        p("Patches go in outgoing/ in the repository, ready for git send-email or to attach to a mail.").class("muted small"),
    ));
    let d = Dialog { title: "git format-patch", width: "", buttons: &[("Cancel", ""), ("Create", "yes")], main: Some(1) };
    if d.show(body, Close::default()).await.as_deref() != Some("yes") {
        return;
    }
    let n = |e: &El| e.is::<HtmlInputElement>().value().parse::<u32>().unwrap_or(1);
    match app::call("git.formatPatch", json!({ "cwd": repo(), "count": n(&count), "version": n(&version), "cover": cover.is::<HtmlInputElement>().checked() })).await {
        Ok(r) => {
            let files = list(&r["files"]);
            app::toast(&format!("Wrote {} file{} to {}", files.len(), s(files.len() as u64), text(&r, "dir")), "ok", 6000);
            if let Some(f) = files.get(1).or(files.first()).and_then(Value::as_str) {
                app::go_to(f, None);
            }
        }
        Err(e) => error(e),
    }
}

/// Where it comes in the sidebar is when this is called
pub fn init() {
    app::add_side(
        "git",
        "Git",
        "Git",
        "git.show",
        |root| {
            let side = commit_box();
            root.add(div("git-view").kid((&side.list, &side.commit)));
            *git().side.borrow_mut() = Some(side);
        },
        || spawn_local(refresh()),
    );
    let soon = || {
        let g = git();
        let turn = g.soon.get() + 1;
        g.soon.set(turn);
        later(400, move || {
            if g.soon.get() == turn {
                spawn_local(refresh());
            }
        });
    };
    for event in ["cpw-saved", "cpw-git", "focus"] {
        on_window(event, move |_| soon());
    }
    app::on_tab(move || {
        if app::active_tab().is_some_and(|t| t.starts_with("file:")) {
            soon();
        }
    });
    app::command("git.show", "Git", &["F6"], false, || async {
        app::show_side("git");
        Ok(())
    });
    app::command("git.log", "Git log", &[], false, || async {
        open_log();
        Ok(())
    });
    app::command("git.commit", "Commit...", &[], false, || async {
        app::show_side("git");
        app::sleep(50).await;
        if let Some(side) = git().side.borrow().as_ref() {
            let _ = side.message.focus();
        }
        Ok(())
    });
    app::command("git.formatPatch", "Format patch...", &[], false, || async {
        format_patch().await;
        Ok(())
    });
    app::command("git.refresh", "Refresh git status", &[], false, || async {
        refresh().await;
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n@@ -9 +9 @@\n-<a>\n+b\n\\ No newline at end of file\n";

    #[test]
    fn a_diff_and_its_hunks() {
        let all = files(DIFF);
        assert_eq!((all.len(), all[0].header.len(), all[0].hunks.len()), (1, 4, 2));
        assert_eq!(all[0].patch(&all[0].hunks[0]), "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n");
        assert_eq!(all[0].hunks[1].lines, ["-<a>", "+b", "\\ No newline at end of file"]);
        assert_eq!(files(""), []);
        assert_eq!(lines(["-<a>", ""], ""), "<div class=\"dl d-del \">-&lt;a&gt;</div><div class=\"dl d-ctx \"> </div>");
    }

    #[test]
    fn a_message_is_looked_at() {
        assert_eq!(advice(""), ("subject 0/72".into(), false));
        assert_eq!(advice("fix it\nwhy"), ("subject 6/72 · leave line 2 blank".into(), true));
        assert_eq!(advice(&format!("я\n\n{}", "x".repeat(73))), ("subject 1/72 · line 3 is over 72".into(), true));
        assert_eq!(advice(&"я".repeat(72)), ("subject 72/72".into(), false));
    }
}
