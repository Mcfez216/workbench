//! `git.*`: through the real git command, so that your own ~/.gitconfig (name,
//! email, signing, diff settings) applies.

use std::process::Stdio;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::paths::{expand, not_started, text};
use crate::rpc::{Answer, answer};
use crate::system::install_hint;

/// What a window can send. Each method uses a few of them.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Params {
    /// Without one: the folder MHDE itself runs in
    cwd: Option<String>,
    file: Option<String>,
    paths: Vec<String>,
    staged: Option<bool>,
    commit: Option<String>,
    context: Option<u32>,
    patch: String,
    reverse: Option<bool>,
    message: Option<String>,
    signoff: Option<bool>,
    amend: Option<bool>,
    limit: Option<u32>,
    name: String,
    create: Option<bool>,
    start: Option<String>,
    count: Option<u32>,
    version: Option<u32>,
    cover: Option<bool>,
    out_dir: Option<String>,
    mbox: String,
    note: Option<String>,
    status: Option<String>,
    init: Option<bool>,
    hash: Option<String>,
}

pub async fn call(method: &str, params: &str) -> Answer {
    let p: Params = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
    let repo = Repo { dir: p.cwd.as_deref().map_or_else(|| ".".into(), |c| text(&expand(c))) };
    let paths = |first: &[&str]| -> Vec<String> { first.iter().map(|s| s.to_string()).chain(["--".into()]).chain(p.paths.iter().cloned()).collect() };
    match method {
        "git.root" => answer(json!({ "root": repo.root().await? })),
        "git.status" => answer(repo.status().await?),
        "git.diff" => answer(json!({ "text": repo.diff(&p).await? })),
        "git.log" => answer(repo.log(&p).await?),
        "git.branches" => answer(repo.branches().await?),
        "git.checkpoint" => answer(repo.checkpoint(p.note.as_deref(), p.status.as_deref(), p.init == Some(true)).await?),
        "git.checkpoints" => answer(repo.checkpoints(p.limit.unwrap_or(40)).await?),
        "git.goBack" => answer(repo.go_back(p.hash.as_deref().unwrap_or_default()).await?),
        "git.commit" => answer(json!({ "output": repo.commit(&p).await? })),
        "git.formatPatch" => answer(repo.format_patch(&p).await?),
        "git.am" => answer(json!({ "output": repo.am(&p.mbox).await? })),
        // the rest have nothing to say but "done"
        _ => {
            match method {
                "git.stage" => repo.git(&paths(&["add"])).await?,
                "git.unstage" => repo.git(&paths(&["restore", "--staged"])).await?,
                "git.discard" => repo.git(&paths(&["restore"])).await?,
                // the "git add -p" habit, by clicking
                "git.applyHunk" => {
                    let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
                    args.extend((p.reverse == Some(true)).then_some("--reverse"));
                    args.push("-");
                    repo.git_with(&args, &p.patch).await?
                }
                "git.switch" if p.create == Some(true) => {
                    let mut args = vec!["switch", "-c", &p.name];
                    args.extend(p.start.as_deref().filter(|s| !s.is_empty()));
                    repo.git(&args).await?
                }
                "git.switch" => repo.git(&["switch", &p.name]).await?,
                "git.init" => repo.git(&["init"]).await?,
                _ => return Err(format!("Unknown method {method}")),
            };
            answer(true)
        }
    }
}

struct Repo {
    dir: String,
}

struct Ran {
    ok: bool,
    out: String,
    err: String,
}

impl Repo {
    /// Whatever happens
    async fn try_git<S: AsRef<str>>(&self, args: &[S], input: &str) -> Result<Ran, String> {
        let mut cmd = Command::new("git");
        cmd.args(args.iter().map(AsRef::as_ref)).current_dir(&self.dir).env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // no console window
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound if !std::path::Path::new(&self.dir).is_dir() => format!("{} isn't a folder", self.dir),
            std::io::ErrorKind::NotFound => format!("git is not installed ({})", install_hint("git")),
            _ => not_started("git", &e),
        })?;
        let mut stdin = child.stdin.take().expect("piped above");
        let input = input.to_string();
        tokio::spawn(async move {
            let _ = stdin.write_all(input.as_bytes()).await; // it may not read it all
        });
        let done = child.wait_with_output().await.map_err(|e| e.to_string())?;
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        Ok(Ran { ok: done.status.success(), out: text(&done.stdout), err: text(&done.stderr) })
    }

    /// Its output; if it fails, what it said is the error
    async fn git_with<S: AsRef<str>>(&self, args: &[S], input: &str) -> Result<String, String> {
        let r = self.try_git(args, input).await?;
        if r.ok {
            return Ok(r.out);
        }
        let said = if r.err.is_empty() { r.out } else { r.err };
        Err(if said.trim().is_empty() { format!("git {} failed", args[0].as_ref()) } else { said.trim().into() })
    }
    async fn git<S: AsRef<str>>(&self, args: &[S]) -> Result<String, String> {
        self.git_with(args, "").await
    }

    async fn root(&self) -> Result<Option<String>, String> {
        let r = self.try_git(&["rev-parse", "--show-toplevel"], "").await?;
        Ok(r.ok.then(|| r.out.trim().to_string()))
    }

    async fn status(&self) -> Result<Value, String> {
        Ok(read_status(&self.git(&["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"]).await?))
    }

    async fn diff(&self, p: &Params) -> Result<String, String> {
        let context = format!("-U{}", p.context.unwrap_or(3));
        if let Some(commit) = p.commit.as_deref().filter(|c| !c.is_empty()) {
            return self.git(&["show", "--stat", "--patch", "--format=fuller", &context, commit]).await;
        }
        let staged = p.staged == Some(true);
        let mut args = vec!["diff", &context];
        args.extend(staged.then_some("--cached"));
        args.push("--");
        let Some(file) = p.file.as_deref().filter(|f| !f.is_empty()) else { return self.git(&args).await };
        args.push(file);
        let out = self.try_git(&args, "").await?.out;
        // nothing, because it's new to git? Then all of it is new. (A file git
        // knows, with nothing changed since the last commit, shows nothing.)
        if out.is_empty() && !staged && !self.try_git(&["ls-files", "--error-unmatch", "--", file], "").await?.ok {
            return Ok(self.try_git(&["diff", "--no-index", "--", "/dev/null", file], "").await?.out);
        }
        Ok(out)
    }

    async fn commit(&self, p: &Params) -> Result<String, String> {
        let (message, amend) = (p.message.as_deref().unwrap_or_default(), p.amend == Some(true));
        if message.trim().is_empty() && !amend {
            return Err("Write a commit message first".into());
        }
        let mut args = vec!["commit", "-F", "-"];
        args.extend((p.signoff != Some(false)).then_some("--signoff"));
        args.extend(amend.then_some("--amend"));
        Ok(self.git_with(&args, message).await?.trim().into())
    }

    async fn log(&self, p: &Params) -> Result<Vec<Value>, String> {
        let limit = format!("-n{}", p.limit.unwrap_or(300));
        let mut args = vec!["log", "--graph", "--format=%x1f%h%x1f%an%x1f%ar%x1f%d%x1f%s", &limit, "--all", "--color=never"];
        if let Some(file) = p.file.as_deref().filter(|f| !f.is_empty()) {
            args.extend(["--", file]);
        }
        let out = self.try_git(&args, "").await?.out;
        let line = |l: &str| match l.split('\x1f').collect::<Vec<_>>()[..] {
            [graph, hash, author, when, refs, subject, ..] => json!({ "graph": graph, "hash": hash, "author": author, "when": when, "refs": refs.trim(), "subject": subject }),
            // only the drawing: | |/
            _ => json!({ "graph": l }),
        };
        Ok(out.split('\n').filter(|l| !l.is_empty()).map(line).collect())
    }

    async fn branches(&self) -> Result<Vec<Value>, String> {
        let out = self.try_git(&["branch", "--all", "--format=%(HEAD)%1f%(refname:short)%1f%(objectname:short)%1f%(contents:subject)"], "").await?.out;
        let one = |l: &str| {
            let [head, name, hash, subject] = l.splitn(4, '\x1f').collect::<Vec<_>>().try_into().ok()?;
            Some(json!({ "current": head == "*", "name": name, "hash": hash, "subject": subject }))
        };
        Ok(out.split('\n').filter_map(one).collect())
    }

    async fn format_patch(&self, p: &Params) -> Result<Value, String> {
        let dir = p.out_dir.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| text(&std::path::Path::new(&self.dir).join("outgoing")));
        let (count, version) = (format!("-{}", p.count.unwrap_or(1)), format!("-v{}", p.version.unwrap_or(1)));
        let mut args = vec!["format-patch", &count, "-o", &dir];
        args.extend((p.cover == Some(true)).then_some("--cover-letter"));
        args.extend((p.version > Some(1)).then_some(version.as_str()));
        let out = self.git(&args).await?;
        Ok(json!({ "files": out.split('\n').filter(|l| !l.is_empty()).collect::<Vec<_>>(), "dir": dir }))
    }

    /// A mail with a patch in it, as a commit
    pub async fn am(&self, mbox: &str) -> Result<String, String> {
        // a file, not stdin: git only says "that isn't a patch" about files
        let mut unique = [0; 8];
        getrandom::fill(&mut unique).map_err(|e| e.to_string())?;
        let file = std::env::temp_dir().join(format!("mhde-am-{:x}.eml", u64::from_ne_bytes(unique)));
        tokio::fs::write(&file, mbox).await.map_err(|e| format!("{}: {e}", text(&file)))?;
        let r = self.try_git(&["am", "-3", &text(&file)], "").await;
        let _ = tokio::fs::remove_file(&file).await;
        let r = r?;
        if !r.ok {
            self.try_git(&["am", "--abort"], "").await?;
            return Err(format!("git am failed and was rolled back:\n{}", (r.out + &r.err).trim()));
        }
        Ok(r.out.trim().into())
    }

    // ---- checkpoints --------------------------------------------------------
    // Git made gentle: "save a checkpoint" commits everything as it is now,
    // noting whether the last build or test run was green. "Go back" puts the
    // files back as they were, after saving the present as a checkpoint too,
    // so nothing is ever lost.

    /// -c options for a name and address, if you haven't told git yours
    async fn who(&self) -> Result<Vec<String>, String> {
        let me = ["USER", "USERNAME"].into_iter().find_map(|k| std::env::var(k).ok().filter(|u| !u.is_empty())).unwrap_or("you".into());
        let mut args = vec![];
        for (key, value) in [("user.name", me.clone()), ("user.email", format!("{me}@localhost"))] {
            if self.try_git(&["config", key], "").await?.out.trim().is_empty() {
                args.extend(["-c".into(), format!("{key}={value}")]);
            }
        }
        Ok(args)
    }

    async fn checkpoint(&self, note: Option<&str>, status: Option<&str>, make_repo: bool) -> Result<Value, String> {
        let top = match self.root().await? {
            Some(top) => top,
            None if !make_repo => return Ok(json!({ "needRepo": true })),
            None => {
                self.git(&["init", "-q"]).await?;
                self.root().await?.ok_or("git init didn't make a repository")?
            }
        };
        let repo = Repo { dir: top.clone() };
        repo.git(&["add", "-A"]).await?;
        let changed = repo.try_git(&["diff", "--cached", "--name-only"], "").await?.out;
        let files: Vec<&str> = changed.split('\n').filter(|f| !f.is_empty()).collect();
        if files.is_empty() && repo.try_git(&["rev-parse", "--verify", "-q", "HEAD"], "").await?.ok {
            return Ok(json!({ "nothing": true, "root": top }));
        }
        let what = match (note.map(str::trim).filter(|n| !n.is_empty()), &files[..]) {
            (Some(note), _) => note.to_string(),
            (None, [one]) => format!("changed {}", one.rsplit('/').next().unwrap_or(one)),
            (None, many) => format!("{} files", many.len()),
        };
        let status = status.unwrap_or("unknown");
        let how = match status {
            "green" => ", builds and tests passing",
            "red" => ", something failing",
            _ => "",
        };
        let message = format!("Checkpoint: {what}\n\n{}{how}\n\nWorkbench-Checkpoint: {status}\n", jiff::ZonedDateTime::now().strftime("%a %H:%M"));
        let mut args = repo.who().await?;
        args.extend(["commit", "-q", "--allow-empty", "-F", "-"].map(String::from));
        repo.git_with(&args, &message).await?;
        let hash = repo.git(&["rev-parse", "--short", "HEAD"]).await?;
        Ok(json!({ "root": top, "hash": hash.trim(), "files": files.len() }))
    }

    async fn checkpoints(&self, limit: u32) -> Result<Value, String> {
        let Some(top) = self.root().await? else { return Ok(json!({ "root": null, "list": [] })) };
        let format = "--format=%h%x1f%ct%x1f%s%x1f%(trailers:key=Workbench-Checkpoint,valueonly,separator=)%x1e";
        let out = Repo { dir: top.clone() }.try_git(&["log", &format!("-n{limit}"), format], "").await?.out;
        let one = |record: &str| {
            // (trim() would take the separators too: they count as spaces)
            let [hash, time, subject, status] = record.trim_matches('\n').splitn(4, '\x1f').collect::<Vec<_>>().try_into().ok()?;
            let status = Some(status.trim()).filter(|s| !s.is_empty());
            Some(json!({ "hash": hash, "time": time.parse::<i64>().unwrap_or(0) * 1000, "subject": subject, "checkpoint": status.is_some(), "status": status }))
        };
        Ok(json!({ "root": top, "list": out.split('\x1e').filter_map(one).collect::<Vec<_>>() }))
    }

    async fn go_back(&self, hash: &str) -> Result<Value, String> {
        if !(4..=40).contains(&hash.len()) || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("Not a checkpoint".into());
        }
        let saved = self.checkpoint(Some(&format!("before going back to {hash}")), None, false).await?;
        let top = self.root().await?.ok_or("Not a git repository")?;
        Repo { dir: top.clone() }.git(&["restore", &format!("--source={hash}"), "--staged", "--worktree", "--", "."]).await?;
        let after = self.checkpoint(Some(&format!("went back to {hash}")), None, false).await?;
        Ok(json!({ "root": top, "saved": saved["hash"], "now": after["hash"] }))
    }
}

/// `git status --porcelain=v2 --branch -z`: a record per file, each ended by a NUL
fn read_status(out: &str) -> Value {
    let (mut branch, mut upstream, mut ahead, mut behind) = ("", "", 0, 0);
    let (mut staged, mut unstaged, mut untracked, mut conflicted) = (vec![], vec![], vec![], vec![]);
    let mut records = out.split('\0');
    while let Some(r) = records.next() {
        let (kind, rest) = r.split_once(' ').unwrap_or((r, ""));
        // the name comes after n fields, and may have spaces in it
        let name = |n: usize| rest.splitn(n, ' ').last().unwrap_or_default();
        match kind {
            "#" => match rest.split_once(' ') {
                Some(("branch.head", b)) => branch = b,
                Some(("branch.upstream", u)) => upstream = u,
                Some(("branch.ab", ab)) => {
                    let mut n = ab.split(' ').map(|n| n[1..].parse().unwrap_or(0));
                    (ahead, behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
                }
                _ => {}
            },
            // 2: renamed, with the old name in the next record
            "1" | "2" => {
                let path = name(if kind == "1" { 8 } else { 9 });
                let (x, y) = (rest.get(..1).unwrap_or("."), rest.get(1..2).unwrap_or("."));
                let from = if kind == "2" { records.next() } else { None };
                if x != "." {
                    let mut file = json!({ "path": path, "code": x });
                    if let Some(from) = from {
                        file["orig"] = from.into();
                    }
                    staged.push(file);
                }
                if y != "." {
                    unstaged.push(json!({ "path": path, "code": y }));
                }
            }
            "u" => conflicted.push(json!({ "path": name(10) })),
            "?" => untracked.push(json!({ "path": rest })),
            _ => {}
        }
    }
    json!({ "branch": branch, "upstream": upstream, "ahead": ahead, "behind": behind, "staged": staged, "unstaged": unstaged, "untracked": untracked, "conflicted": conflicted })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_records() {
        let s = read_status("# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 aaa bbb a b.c\0\
            2 RM N... 100644 100644 100644 aaa bbb R100 new name.c\0old name.c\0\
            u UU N... 100644 100644 100644 100644 a b c both.c\0? new file\0");
        assert_eq!((&s["branch"], &s["upstream"], &s["ahead"], &s["behind"]), (&json!("main"), &json!("origin/main"), &json!(2), &json!(1)));
        assert_eq!(s["staged"], json!([{ "path": "new name.c", "code": "R", "orig": "old name.c" }]));
        assert_eq!(s["unstaged"], json!([{ "path": "a b.c", "code": "M" }, { "path": "new name.c", "code": "M" }]));
        assert_eq!((&s["conflicted"], &s["untracked"]), (&json!([{ "path": "both.c" }]), &json!([{ "path": "new file" }])));
    }
}
