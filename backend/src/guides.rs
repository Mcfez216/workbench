//! `guides.*`: your notes vaults, any folders of Markdown notes, read straight
//! from the disk so the app always shows them as they are now. The window
//! turns the Markdown into a page; this finds notes, links, tags and revision
//! cards in it.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::{NoExpand, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{Config, Vault};
use crate::files::{by_name, by_number, failed};
use crate::paths::{expand, name, text, tidy};
use crate::rpc::{Answer, answer};

/// A regular expression, made the first time it's used
macro_rules! re {
    ($re:expr) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("checked by the tests"));
        &*RE
    }};
}

pub struct Guides {
    config: Arc<Config>,
    /// Asked for several times in a row when a note opens
    links: Mutex<Option<(Instant, Arc<Vec<Linked>>)>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Note {
    name: String,
    path: PathBuf,
    /// Inside the vault, with / between, or ""
    folder: String,
    phase: Option<u32>,
    /// The vault's folder
    vault: PathBuf,
    vault_name: String,
}

/// A note, and what's in it
struct Linked {
    note: Note,
    text: String,
    links: Vec<String>,
    tags: Vec<String>,
    /// The notes it links to
    out: Vec<PathBuf>,
    /// Links that go nowhere yet
    missing: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Params {
    name: Option<String>,
    file: Option<String>,
    vault: Option<String>,
    query: String,
    limit: Option<usize>,
    rel: String,
    folder: Option<String>,
    /// Its name; false for none; nothing for the vault's usual one
    template: Value,
    text: Option<String>,
    index: usize,
    done: Option<bool>,
    expect_text: Option<String>,
}

impl Params {
    fn vault(&self) -> Option<PathBuf> {
        self.vault.as_deref().filter(|v| !v.is_empty()).map(|v| tidy(&expand(v)))
    }
}

impl Guides {
    pub fn new(config: Arc<Config>) -> Self {
        Guides { config, links: Mutex::default() }
    }

    pub fn call(&self, method: &str, params: &str) -> Answer {
        let p: Params = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        match method {
            "guides.list" => answer(self.list()?),
            "guides.read" => answer(self.read(&p)?),
            "guides.search" => answer(self.search(&p)?),
            "guides.codePath" => answer(self.code_path(&p)),
            "guides.cards" => answer(self.cards()?),
            "guides.backlinks" => answer(self.backlinks(&p)?),
            "guides.graph" => answer(self.graph(&p)?),
            "guides.tags" => answer(self.tags(&p)?),
            "guides.create" => answer(self.create(&p)?),
            "guides.daily" => answer(self.daily(p)?),
            "guides.toggleTask" => answer(self.toggle_task(&p)?),
            _ => Err(format!("Unknown method {method}")),
        }
    }

    // ---- finding notes ------------------------------------------------------

    fn vaults(&self) -> Result<Vec<Vault>, String> {
        let v = self.config.vaults();
        if v.is_empty() {
            return Err("Add a vault in Settings → Guides (a folder of notes, like your CPP-Path vault with \"CPP Start Here.md\" in it)".into());
        }
        Ok(v)
    }

    /// The vault a file is in: nothing outside them is read or changed here
    fn vault_of(&self, file: &Path) -> Result<Vault, String> {
        self.vaults()?.into_iter().find(|v| file != v.path && file.starts_with(&v.path)).ok_or("That file is outside your vaults".into())
    }

    fn list(&self) -> Result<Value, String> {
        let vaults = self.vaults()?;
        let (mut notes, mut info) = (vec![], vec![]);
        for v in &vaults {
            let mut about = json!({ "path": v.path, "name": v.name });
            match scan(v) {
                Ok(n) => {
                    about["count"] = n.len().into();
                    about["start"] = start_note(&n).into();
                    notes.extend(n);
                }
                Err(e) => {
                    about["count"] = 0.into();
                    about["error"] = e.into();
                }
            }
            info.push(about);
        }
        Ok(json!({ "root": vaults[0].path, "vaults": info, "notes": notes, "at": jiff::Timestamp::now().as_millisecond() }))
    }

    /// Every note in every vault that can be read
    fn notes(&self) -> Result<Vec<Note>, String> {
        Ok(self.vaults()?.iter().filter_map(|v| scan(v).ok()).flatten().collect())
    }

    fn read(&self, p: &Params) -> Result<Value, String> {
        let file = match p.file.as_deref().filter(|f| !f.is_empty()) {
            Some(f) => tidy(Path::new(f)),
            None => {
                let wanted = p.name.as_deref().unwrap_or_default();
                let notes = self.notes()?;
                find(&notes, |n| n, wanted, p.vault().as_deref()).ok_or(format!("No note called \"{wanted}\""))?.path.clone()
            }
        };
        let v = self.vault_of(&file)?;
        let title = name(&file);
        Ok(json!({ "name": title.strip_suffix(".md").unwrap_or(&title), "path": file, "vault": v.path, "vaultName": v.name, "text": read(&file)? }))
    }

    fn search(&self, p: &Params) -> Result<Vec<Value>, String> {
        let (limit, vault, query) = (p.limit.unwrap_or(200), p.vault(), p.query.to_lowercase());
        let mut hits = std::collections::VecDeque::new();
        for n in self.notes()?.iter().filter(|n| vault.as_ref().is_none_or(|v| n.vault == *v)) {
            let hit = |line: usize, text: &str| json!({ "name": n.name, "vault": n.vault, "vaultName": n.vault_name, "line": line, "text": text });
            for (i, line) in read(&n.path)?.split('\n').enumerate() {
                if hits.len() < limit && line.to_lowercase().contains(&query) {
                    hits.push_back(hit(i + 1, &start(line)));
                }
            }
            // a title is the best kind of hit
            if hits.len() < limit && n.name.to_lowercase().contains(&query) {
                hits.push_front(hit(1, "(note title)"));
            }
        }
        Ok(hits.into())
    }

    /// `_code/projects/P01_text_stats/text_stats.cpp` in a note: your working
    /// copy in the workspace if there is one, then the other folders you have
    /// open, then the copy inside the note's own vault, then other vaults
    fn code_path(&self, p: &Params) -> Value {
        let rel = p.rel.strip_prefix("_code/").unwrap_or(&p.rel);
        let settings = self.config.get();
        let open = [&settings["workspace"]].into_iter().chain(settings["folders"].as_array().into_iter().flatten()).filter_map(Value::as_str).filter(|f| !f.is_empty());
        let mut tried: Vec<PathBuf> = open.map(|f| tidy(&expand(f).join(rel))).collect();
        let own = p.vault();
        let mut vaults = self.config.vaults();
        vaults.sort_by_key(|v| Some(&v.path) != own.as_ref()); // false comes first
        tried.extend(vaults.iter().map(|v| tidy(&v.path.join("_code").join(rel))));
        match tried.iter().find(|c| c.exists()) {
            Some(found) => json!({ "path": found }),
            None => json!({ "path": null, "tried": tried }),
        }
    }

    // ---- links and tags -----------------------------------------------------

    fn links(&self) -> Result<Arc<Vec<Linked>>, String> {
        let mut kept = self.links.lock().unwrap();
        if let Some((when, links)) = &*kept
            && when.elapsed() < Duration::from_secs(3)
        {
            return Ok(links.clone());
        }
        let mut all: Vec<Linked> = vec![];
        for note in self.notes()? {
            let Ok(text) = read(&note.path) else { continue };
            let (links, tags) = parse(&text);
            all.push(Linked { note, text, links, tags, out: vec![], missing: vec![] });
        }
        for i in 0..all.len() {
            let (mut out, mut missing) = (vec![], vec![]);
            for link in &all[i].links {
                match find(&all, |l| &l.note, link, Some(&all[i].note.vault)) {
                    Some(to) if to.note.path == all[i].note.path || out.contains(&to.note.path) => {}
                    Some(to) => out.push(to.note.path.clone()),
                    None if missing.contains(link) => {}
                    None => missing.push(link.clone()),
                }
            }
            (all[i].out, all[i].missing) = (out, missing);
        }
        let all = Arc::new(all);
        *kept = Some((Instant::now(), all.clone()));
        Ok(all)
    }

    /// Who links here, with the line that does it, plus this note's own tags
    /// and the links in it that go nowhere yet
    fn backlinks(&self, p: &Params) -> Result<Value, String> {
        let file = tidy(Path::new(p.file.as_deref().unwrap_or_default()));
        let all = self.links()?;
        let me = all.iter().find(|l| l.note.path == file).ok_or("That note is not in your vaults")?;
        let names = [me.note.name.to_lowercase(), me.note.inside()];
        let from = all.iter().filter(|l| l.note.path != file && l.out.contains(&file)).map(|l| {
            let body = without_fences(&l.text);
            let line = body.split('\n').find(|line| targets(line).any(|t| names.contains(&t.to_lowercase())));
            let mut one = l.note.brief();
            one["line"] = start(line.unwrap_or_default()).into();
            one
        });
        Ok(json!({ "from": from.collect::<Vec<_>>(), "tags": me.tags, "missing": me.missing, "out": me.out.len() }))
    }

    /// Notes and the links between them, for the graph view
    fn graph(&self, p: &Params) -> Result<Value, String> {
        let (all, vault) = (self.links()?, p.vault());
        let mine: Vec<&Linked> = all.iter().filter(|l| vault.as_ref().is_none_or(|v| l.note.vault == *v)).collect();
        let index: HashMap<&Path, usize> = mine.iter().enumerate().map(|(i, l)| (l.note.path.as_path(), i)).collect();
        let edges: Vec<_> = mine.iter().enumerate().flat_map(|(i, l)| l.out.iter().filter_map(|o| index.get(o.as_path())).map(move |to| (i, *to))).collect();
        let node = |l: &&Linked| {
            let mut n = l.note.brief();
            n["phase"] = l.note.phase.into();
            n["tags"] = l.tags.clone().into();
            n["missing"] = l.missing.len().into();
            n
        };
        Ok(json!({ "nodes": mine.iter().map(node).collect::<Vec<_>>(), "edges": edges }))
    }

    /// Every tag, with the notes that carry it: the most used first
    fn tags(&self, p: &Params) -> Result<Vec<Value>, String> {
        let (all, vault) = (self.links()?, p.vault());
        let mut by_tag: HashMap<&str, Vec<Value>> = HashMap::new();
        for l in all.iter().filter(|l| vault.as_ref().is_none_or(|v| l.note.vault == *v)) {
            for t in &l.tags {
                by_tag.entry(t).or_default().push(l.note.brief());
            }
        }
        let mut tags: Vec<_> = by_tag.into_iter().collect();
        tags.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| by_name(a.0, b.0)));
        Ok(tags.into_iter().map(|(tag, notes)| json!({ "tag": tag, "notes": notes })).collect())
    }

    // ---- revision cards -----------------------------------------------------

    /// Three decks: every "question" callout (its answer folded inside), every
    /// "Why this matters" at the top of a note, and the rows of the cheat
    /// sheets' tables
    fn cards(&self) -> Result<Value, String> {
        let vaults = self.vaults()?;
        let (mut questions, mut why, mut reference) = (vec![], vec![], vec![]);
        for n in self.notes()? {
            let src = read(&n.path)?;
            let parked = re!(r"(^|/)Parked(/|$)").is_match(&n.folder) || re!(r"(?m)^tags:.*\bparked\b").is_match(&src);
            if n.is_template() || parked {
                continue;
            }
            let card = |phase: Option<u32>, q: String, a: String| json!({ "note": n.name, "vault": n.vault, "vaultName": n.vault_name, "phase": phase, "q": q, "a": a });
            let lines: Vec<&str> = src.split('\n').collect();
            for c in callouts(&lines) {
                // "Phase Gates" has a part for each phase
                let phase = if n.name.ends_with("Phase Gates") {
                    lines[..c.line].iter().rev().find_map(|l| re!(r"^## Gate ([0-9]+)").captures(l)?[1].parse().ok())
                } else {
                    n.phase
                };
                match c.kind {
                    "question" => questions.push(card(phase, c.title.into(), c.body)),
                    "abstract" if !c.body.trim().is_empty() => {
                        let plain = c.title.is_empty() || c.title.eq_ignore_ascii_case("why this matters");
                        let topic = re!(r"^[0-9]+\.[0-9]+\s+").replace(&n.name, "");
                        why.push(card(phase, if plain { format!("Why does \"{topic}\" matter?") } else { format!("{}: {}", n.name, c.title) }, c.body));
                    }
                    _ => {}
                }
            }
            if n.name.starts_with("Cheat Sheet") {
                for r in table_rows(&lines) {
                    let column = |i: usize| r.header.get(i).map(String::as_str).filter(|h| !h.is_empty());
                    let a: Vec<String> = r.cells.iter().enumerate().skip(1).map(|(i, c)| column(i).map_or(c.clone(), |h| format!("**{h}:** {c}"))).collect();
                    let q = match column(0) {
                        Some(h) if r.heading.is_empty() => format!("{h}: {}", r.cells[0]),
                        Some(h) => format!("{} · {h}: {}", r.heading, r.cells[0]),
                        None => r.cells[0].clone(),
                    };
                    reference.push(card(None, q, a.join("\n\n")));
                }
            }
        }
        Ok(json!({ "root": vaults[0].path, "vaults": vaults, "questions": questions, "why": why, "reference": reference }))
    }

    // ---- writing ------------------------------------------------------------

    /// Make a new note, never replacing one: in a vault, perhaps in a folder,
    /// from the vault's template or a blank page with the title on top
    fn create(&self, p: &Params) -> Result<Value, String> {
        let vaults = self.vaults()?;
        let wanted = p.vault();
        let v = vaults.iter().find(|v| Some(&v.path) == wanted.as_ref()).unwrap_or(&vaults[0]);
        let title = p.name.as_deref().unwrap_or_default();
        let rel = clean_name(&p.folder.as_deref().filter(|f| !f.is_empty()).map_or(title.into(), |f| format!("{f}/{title}")))?;
        let file = v.path.join(format!("{rel}.md").replace('/', std::path::MAIN_SEPARATOR_STR));
        let title = rel.rsplit('/').next().unwrap_or(&rel);
        if file.exists() {
            return Ok(json!({ "path": file, "name": title, "vault": v.path, "existed": true }));
        }
        let body = match (&p.text, &p.template) {
            (Some(text), _) => Some(text.clone()),
            (None, Value::Bool(false)) => None,
            (None, which) => template(v, title, which.as_str().filter(|w| !w.is_empty()))?,
        };
        let front = re!(r"^---\n(?s:.*?)\n---\n?");
        let body = match body {
            None => format!("# {title}\n\n"),
            Some(b) if re!(r"(?m)^#\s").is_match(&front.replace(&b, "")) => b,
            Some(b) => {
                let at = front.find(&b).map_or(0, |m| m.end());
                format!("{}# {title}\n\n{}", &b[..at], &b[at..])
            }
        };
        let dir = file.parent().unwrap_or(&v.path);
        fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;
        fs::File::create_new(&file).and_then(|mut f| std::io::Write::write_all(&mut f, body.as_bytes())).map_err(failed("open", &file))?;
        self.links.lock().unwrap().take();
        Ok(json!({ "path": file, "name": title, "vault": v.path, "existed": false }))
    }

    /// Today's note, Daily/2026-11-24.md: made the first time
    fn daily(&self, p: Params) -> Result<Value, String> {
        let d = jiff::ZonedDateTime::now().date().to_string();
        let text = format!(
            "---\ntags: [daily]\n---\n# {d}\n\n## Today I want to\n\n- [ ] Read one note\n- [ ] Write and run one program\n\n## What I learned\n\n- \n\n## Stuck on\n\n- \n"
        );
        self.create(&Params { vault: p.vault, name: Some(d), folder: Some("Daily".into()), text: Some(text), ..Params::default() })
    }

    /// Tick or untick a note's nth task box (- [ ]). It counts the ones the
    /// page shows: none inside code blocks.
    fn toggle_task(&self, p: &Params) -> Result<Value, String> {
        let file = tidy(Path::new(p.file.as_deref().unwrap_or_default()));
        self.vault_of(&file)?;
        let text = read(&file)?;
        let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
        let (mut fence, mut seen) = (false, 0);
        for i in 0..lines.len() {
            if lines[i].trim_start().starts_with("```") || lines[i].trim_start().starts_with("~~~") {
                fence = !fence;
            }
            let Some(m) = re!(r"^(?:\s*>)*\s*(?:[-*+]|[0-9]+[.)])\s+\[([ xX])\](?:\s|$)").captures(&lines[i]).filter(|_| !fence) else { continue };
            seen += 1;
            if seen <= p.index {
                continue;
            }
            if p.expect_text.as_ref().is_some_and(|t| !lines[i].contains(t)) {
                return Err("The note changed on disk: reload it and try again".into());
            }
            let (at, done) = (m.get(1).expect("in every match").range(), p.done == Some(true));
            lines[i].replace_range(at, if done { "x" } else { " " });
            fs::write(&file, lines.join("\n")).map_err(failed("open", &file))?;
            self.links.lock().unwrap().take();
            return Ok(json!({ "done": done, "line": i + 1 }));
        }
        Err("That task box is no longer in the note: reload it".into())
    }
}

impl Note {
    fn brief(&self) -> Value {
        json!({ "name": self.name, "path": self.path, "vault": self.vault, "vaultName": self.vault_name, "folder": self.folder })
    }
    /// "phase 1/pointers": its name inside the vault, for comparing
    fn inside(&self) -> String {
        if self.folder.is_empty() { self.name.to_lowercase() } else { format!("{}/{}", self.folder, self.name).to_lowercase() }
    }
    fn is_template(&self) -> bool {
        matches!(self.folder.split('/').next(), Some("Template" | "Templates"))
    }
}

fn read(p: &Path) -> Result<String, String> {
    fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(failed("open", p))
}

/// Enough of a line to recognise it by
fn start(line: &str) -> String {
    line.trim().chars().take(240).collect()
}

/// A vault's notes, in the order a person expects: 1.2 before 1.10
fn scan(v: &Vault) -> Result<Vec<Note>, String> {
    fn walk(v: &Vault, dir: &Path, notes: &mut Vec<Note>) -> Result<(), String> {
        for e in fs::read_dir(dir).map_err(failed("scandir", dir))?.flatten() {
            let (file, path) = (e.file_name().to_string_lossy().into_owned(), e.path());
            if file.starts_with('.') || file == "_code" || file == "node_modules" {
                continue;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(v, &path, notes)?;
            } else if let Some(title) = file.strip_suffix(".md") {
                let folder = text(dir.strip_prefix(&v.path).unwrap_or(dir)).replace(MAIN_SEPARATOR, "/");
                let src = read(&path)?;
                let phase = re!(r"(?m)^phase:\s*([0-9]+)").captures(&src).or_else(|| re!(r"^Phase ([0-9]+)\b").captures(&folder)).and_then(|m| m[1].parse().ok());
                notes.push(Note { name: title.into(), path, folder, phase, vault: v.path.clone(), vault_name: v.name.clone() });
            }
        }
        Ok(())
    }
    if !v.path.exists() {
        return Err(format!("{} isn't there", text(&v.path)));
    }
    let mut notes = vec![];
    walk(v, &v.path, &mut notes)?;
    notes.sort_by(|a, b| by_name(&a.folder, &b.folder).then_with(|| by_number(&a.name, &b.name)));
    Ok(notes)
}

/// The note to open first: "... Start Here", or else a README or an index
fn start_note(notes: &[Note]) -> Option<&str> {
    let top = || notes.iter().filter(|n| n.folder.is_empty());
    let named = |re: &Regex| top().find(|n| re.is_match(&n.name));
    let pick = named(re!(r"(?i)start here$")).or_else(|| named(re!(r"(?i)^(readme|index|home)$"))).or_else(|| top().next()).or(notes.first());
    pick.map(|n| n.name.as_str())
}

/// A note by its name, or by its path inside the vault. The link's own vault
/// comes first, so two vaults can both have a "Start Here".
fn find<'a, T>(all: &'a [T], note: impl Fn(&T) -> &Note, wanted: &str, vault: Option<&Path>) -> Option<&'a T> {
    let wanted = wanted.to_lowercase().replace('\\', "/");
    let wanted = wanted.strip_suffix(".md").unwrap_or(&wanted);
    let within = |own: bool| {
        let pool = || all.iter().filter(|t| !own || Some(note(t).vault.as_path()) == vault);
        pool().find(|t| note(t).name.to_lowercase() == wanted).or_else(|| pool().find(|t| note(t).inside() == wanted))
    };
    within(true).or_else(|| within(false))
}

// ---- reading Markdown -------------------------------------------------------

struct Callout<'a> {
    kind: &'a str,
    title: &'a str,
    body: String,
    line: usize,
}

/// `> [!question]- What is...` and the quoted lines under it
fn callouts<'a>(lines: &[&'a str]) -> Vec<Callout<'a>> {
    let (mut out, mut fence, mut i) = (vec![], false, 0);
    while i < lines.len() {
        fence ^= lines[i].starts_with("```");
        let found = re!(r"^> \[!([a-z-]+)\][+-]?\s*(.*)$").captures(lines[i]).filter(|_| !fence);
        let from = i;
        i += 1;
        if let Some(m) = found {
            let quoted = lines[i..].iter().map_while(|l| l.strip_prefix('>')).map(|l| l.strip_prefix(' ').unwrap_or(l)).collect::<Vec<_>>();
            i += quoted.len();
            let part = |n| m.get(n).map_or("", |m| m.as_str());
            out.push(Callout { kind: part(1), title: part(2).trim(), body: quoted.join("\n"), line: from });
        }
    }
    out
}

struct Row {
    /// What the table is under
    heading: String,
    header: Vec<String>,
    cells: Vec<String>,
}

fn table_rows(lines: &[&str]) -> Vec<Row> {
    let (mut rows, mut header, mut heading) = (vec![], None, String::new());
    for l in lines {
        if let Some(m) = re!(r"^#{2,4}\s+(.*)$").captures(l) {
            (heading, header) = (m[1].trim().into(), None);
        } else if !l.starts_with('|') {
            header = None;
        } else if !re!(r"^\|[\s:|-]+\|\s*$").is_match(l) {
            // \| is a | inside a cell
            let l = l.replace("\\|", "\0");
            let l = l.trim();
            let l = l.strip_prefix('|').unwrap_or(l);
            let l = l.strip_suffix('|').unwrap_or(l);
            let cells: Vec<String> = l.split('|').map(|c| c.trim().replace('\0', "|")).collect();
            match &header {
                None => header = Some(cells),
                Some(h) if cells.len() > 1 && !cells[0].is_empty() => rows.push(Row { heading: heading.clone(), header: h.clone(), cells }),
                _ => {}
            }
        }
    }
    rows
}

/// Without ``` blocks: `[[nodiscard]]` in C++ isn't a link
fn without_fences(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let (mut out, mut i) = (vec![], 0);
    while i < lines.len() {
        let end = ["```", "~~~"].into_iter().find(|f| lines[i].starts_with(f)).and_then(|f| lines[i + 1..].iter().position(|l| l.starts_with(f)));
        out.push(if end.is_some() { "" } else { lines[i] });
        i += end.map_or(1, |n| n + 2);
    }
    out.join("\n")
}

/// What the [[links]] in some text point to
fn targets(text: &str) -> impl Iterator<Item = String> {
    let target = |m: regex::Captures| {
        let t = m[1].replace("\\|", "|");
        t.split(['|', '#']).next().unwrap_or_default().trim().to_string()
    };
    re!(r"\[\[([^\]\n]+)\]\]").captures_iter(text).map(target).filter(|t| !t.is_empty())
}

/// The tags in a note's front matter, in any of the ways to write them
fn front_tags(text: &str) -> Vec<String> {
    let Some(front) = re!(r"^---\n((?s).*?)\n---").captures(text) else { return vec![] };
    let front = &front[1];
    let clean = |t: &str| {
        let t = t.trim();
        let t = t.strip_prefix(['"', '\'']).unwrap_or(t);
        let t = t.strip_suffix(['"', '\'']).unwrap_or(t);
        t.strip_prefix('#').unwrap_or(t).to_string()
    };
    let tags: Vec<String> = if let Some(m) = re!(r"(?m)^tags:\s*\[([^\]]*)\]").captures(front) {
        m[1].split(',').map(clean).collect()
    } else if let Some(m) = re!(r"(?m)^tags:\s*\n((?:\s+-\s*.*\n?)+)").captures(front) {
        m[1].split('\n').map(|l| clean(re!(r"^\s+-\s*").replace(l, "").as_ref())).collect()
    } else if let Some(m) = re!(r"(?m)^tags:\s*(\S.*)$").captures(front) {
        re!(r"[\s,]+").split(&m[1]).map(|t| t.strip_prefix('#').unwrap_or(t).to_string()).collect()
    } else {
        vec![]
    };
    tags.into_iter().filter(|t| !t.is_empty()).collect()
}

/// (what a note links to, its tags)
fn parse(text: &str) -> (Vec<String>, Vec<String>) {
    let body = without_fences(&re!(r"^---\n(?s:.*?)\n---\n?").replace(text, ""));
    let body = re!(r"`[^`\n]*`").replace_all(&body, "");
    let inline = re!(r"(?:^|[\s(])#([\p{L}_][\p{L}\p{N}_/-]*)").captures_iter(&body).map(|m| {
        let t = m[1].to_lowercase();
        t.strip_suffix('/').unwrap_or(&t).to_string()
    });
    let mut seen = HashSet::new();
    let tags = front_tags(text).into_iter().map(|t| t.to_lowercase()).chain(inline).filter(|t| seen.insert(t.clone())).collect();
    (targets(&body).collect(), tags)
}

// ---- new notes --------------------------------------------------------------

/// A name that's safe for a file: no ../, and nothing Windows or Obsidian
/// refuses
fn clean_name(name: &str) -> Result<String, String> {
    let allowed: String = name.chars().filter(|c| !r#"\:*?"<>|#^[]"#.contains(*c)).collect();
    let parts: Vec<String> = allowed.split('/').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    if parts.iter().any(|p| p.is_empty() || p.starts_with('.')) {
        return Err(format!("\"{name}\" can't be a note name"));
    }
    Ok(parts.join("/"))
}

/// The vault's own template, if it has one (Templates/Note Template.md, or any
/// note in Templates), with {{title}}, {{date}} and {{time}} filled in
fn template(v: &Vault, title: &str, which: Option<&str>) -> Result<Option<String>, String> {
    let all: Vec<Note> = scan(v)?.into_iter().filter(Note::is_template).collect();
    let found = match which {
        Some(w) => all.iter().find(|n| n.name.to_lowercase() == w.to_lowercase()),
        None => all.iter().find(|n| n.name.to_lowercase().contains("note template")).or(all.first()),
    };
    let Some(note) = found else { return Ok(None) };
    let (text, now) = (read(&note.path)?, jiff::ZonedDateTime::now());
    let text = re!(r"(?i)\{\{\s*title\s*\}\}").replace_all(&text, NoExpand(title));
    let text = re!(r"(?i)\{\{\s*date(?::[^}]*)?\s*\}\}").replace_all(&text, NoExpand(&now.date().to_string()));
    Ok(Some(re!(r"(?i)\{\{\s*time\s*\}\}").replace_all(&text, NoExpand(&now.strftime("%H:%M").to_string())).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_tags() {
        let text = "---\ntags: [One, \"two\"]\n---\n# T\nsee [[A Note|this]], ![[b#part]] and `[[code]]` #three/ (#Four)\n```cpp\n[[nodiscard]] #no\n```\n[[A\\|x]] a#no #one";
        let (links, tags) = parse(text);
        assert_eq!(links, ["A Note", "b", "A"]);
        assert_eq!(tags, ["one", "two", "three", "four"]);
        assert_eq!(front_tags("---\ntags:\n  - a\n  - '#b'\nx: 1\n---\n"), ["a", "b"]);
        assert_eq!(front_tags("---\ntags: a, #b c\n---\n"), ["a", "b", "c"]);
        // never closed: not a block
        assert_eq!(without_fences("```\na\n~~~\nb\n~~~\nc"), "```\na\n\nc");
    }

    #[test]
    fn names_for_notes() {
        assert_eq!(clean_name("Phase 1/ What:  is a* pointer? ").unwrap(), "Phase 1/What is a pointer");
        for bad in ["", "../x", "a//b", ".hidden", "a/..", "???"] {
            assert!(clean_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cards_from_notes() {
        let lines: Vec<&str> = "> [!question]- Why?\n> Because.\n>\n> So.\nx\n```\n> [!question] no\n```\n## Which\n| Need | Use |\n|---|---|\n| a \\| b | c |\n| | d |".split('\n').collect();
        let c = callouts(&lines);
        assert_eq!((c.len(), c[0].kind, c[0].title, c[0].body.as_str()), (1, "question", "Why?", "Because.\n\nSo."));
        let r = table_rows(&lines);
        assert_eq!((r.len(), r[0].heading.as_str(), &r[0].header[..], &r[0].cells[..]), (1, "Which", &["Need".into(), "Use".into()][..], &["a | b".into(), "c".into()][..]));
    }
}
