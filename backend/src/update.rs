//! `update.*`: is there a newer MHDE, and get it.
//!
//! Three kinds of copy:
//! - `ready`: the ready-made Windows download, which has a build.json saying
//!   what it was made from. windows/Update.ps1 looks for a newer one, fetches
//!   it, checks it and runs its installer. (PowerShell, because its downloads
//!   use Windows' proxy, sign-in and certificates by themselves.)
//! - `git`: a clone. `git pull`, and the next start compiles what changed.
//! - `source`: anything else. You update it the way you got it.
//!
//! Nothing about you or your computer is sent: it reads one public file.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::rpc::{Answer, answer};

pub const PAGE: &str = "https://github.com/mcfez216/workbench/releases/tag/windows-build";

#[cfg(windows)]
const NO_CONSOLE: u32 = 0x0800_0000;

pub struct Update {
    root: PathBuf,
}

/// build.json, in the ready-made download
#[derive(Deserialize)]
struct Build {
    commit: String,
    /// When that commit was made, in seconds since 1970
    date: i64,
}

/// latest.json, next to the download
#[derive(Deserialize)]
struct Latest {
    commit: String,
    date: i64,
    size: u64,
    /// Newest first
    changes: Vec<Change>,
}

#[derive(Deserialize)]
struct Change {
    commit: String,
    text: String,
}

impl Latest {
    fn is_newer_than(&self, mine: &Build) -> bool {
        self.commit != mine.commit && self.date > mine.date
    }
    /// What has changed since `mine`
    fn since(&self, mine: &Build) -> Vec<&str> {
        self.changes.iter().take_while(|c| c.commit != mine.commit).map(|c| c.text.as_str()).collect()
    }
}

impl Update {
    pub fn new(root: &Path) -> Self {
        Update { root: root.to_path_buf() }
    }

    fn build(&self) -> Option<Build> {
        serde_json::from_str(&fs::read_to_string(self.root.join("build.json")).ok()?).ok()
    }

    fn kind(&self) -> &'static str {
        match () {
            () if cfg!(windows) && self.build().is_some() => "ready",
            () if self.root.join(".git").exists() => "git",
            () => "source",
        }
    }

    pub async fn call(&self, method: &str) -> Answer {
        let kind = self.kind();
        match (method, kind) {
            ("update.check", "ready") => self.check_ready().await,
            ("update.check", "git") => self.check_git().await,
            ("update.check", _) => answer(json!({ "kind": kind, "available": false, "page": PAGE })),
            ("update.get", "ready") => self.script("-Get").await.and_then(|_| answer(json!({ "ok": true }))),
            // the page closes the app next: the installer is waiting for that
            ("update.install", "ready") => self.install().await.and_then(|_| answer(json!({ "ok": true }))),
            ("update.get", "git") => {
                self.git(&["pull", "--ff-only", "--quiet"]).await?;
                answer(json!({ "ok": true, "restart": true }))
            }
            _ => Err(format!("This copy of MHDE can't update itself. The newest one is at {PAGE}")),
        }
    }

    async fn check_ready(&self) -> Answer {
        let mine = self.build().ok_or("build.json is gone")?;
        let said = self.script("-Check").await?;
        let latest: Latest = serde_json::from_str(said.trim()).map_err(|e| format!("The list of versions isn't readable: {e}"))?;
        let available = latest.is_newer_than(&mine);
        let changes = if available { latest.since(&mine) } else { vec![] };
        answer(json!({ "kind": "ready", "available": available, "current": mine.commit, "latest": latest.commit, "size": latest.size, "changes": changes, "page": PAGE }))
    }

    async fn check_git(&self) -> Answer {
        let mine = self.git(&["rev-parse", "HEAD"]).await?;
        // a branch of your own has nowhere to get updates from
        if self.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]).await.is_err() {
            return answer(json!({ "kind": "git", "available": false, "current": mine.trim(), "page": PAGE }));
        }
        self.git(&["fetch", "--quiet"]).await?;
        let log = self.git(&["log", "--format=%s", "HEAD..@{upstream}"]).await?;
        let latest = self.git(&["rev-parse", "@{upstream}"]).await?;
        let changes: Vec<Value> = log.lines().map(Value::from).collect();
        answer(json!({ "kind": "git", "available": !changes.is_empty(), "current": mine.trim(), "latest": latest.trim(), "changes": changes, "page": PAGE }))
    }

    async fn git(&self, args: &[&str]) -> Result<String, String> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root).args(args).env("GIT_TERMINAL_PROMPT", "0");
        output(cmd, "git").await
    }

    async fn script(&self, what: &str) -> Result<String, String> {
        output(self.powershell(what), "PowerShell").await
    }

    fn powershell(&self, what: &str) -> Command {
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(self.root.join("windows").join("Update.ps1")).arg(what);
        #[cfg(windows)]
        cmd.creation_flags(NO_CONSOLE);
        cmd
    }

    /// Starts the installer. Its output isn't read: the installer's own window
    /// would keep hold of a pipe, so waiting for the end of one is waiting for
    /// the installer, which is itself waiting for MHDE to close.
    async fn install(&self) -> Result<(), String> {
        let null = std::process::Stdio::null;
        let status = self.powershell("-Install").stdin(null()).stdout(null()).stderr(null()).status().await;
        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("The installer didn't start ({s}). Download it yourself from {PAGE}")),
            Err(e) => Err(format!("PowerShell didn't start: {e}")),
        }
    }
}

/// What it printed, or what went wrong in its own words
async fn output(mut cmd: Command, name: &str) -> Result<String, String> {
    #[cfg(windows)]
    cmd.creation_flags(NO_CONSOLE);
    let out = cmd.stdin(std::process::Stdio::null()).kill_on_drop(true).output().await.map_err(|e| format!("{name} didn't start: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(if why.trim().is_empty() { format!("{name} stopped ({})", out.status) } else { why.trim().to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latest() -> Latest {
        serde_json::from_str(r#"{"commit":"c","date":30,"size":1,"sha256":"","changes":[{"commit":"c","text":"three"},{"commit":"b","text":"two"},{"commit":"a","text":"one"}]}"#).unwrap()
    }

    #[test]
    fn says_what_changed_since_yours() {
        let mine = Build { commit: "a".into(), date: 10 };
        assert!(latest().is_newer_than(&mine));
        assert_eq!(latest().since(&mine), ["three", "two"]);
    }

    #[tokio::test]
    async fn a_clone_pulls_what_is_new() {
        let dir = std::env::temp_dir().join(format!("mhde-update-{}", std::process::id()));
        let git = |at: &Path, args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"];
            let out = std::process::Command::new("git").arg("-C").arg(at).args(who).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let (from, clone) = (dir.join("from"), dir.join("clone"));
        fs::create_dir_all(&from).unwrap();
        git(&from, &["init", "-q"]);
        git(&from, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&dir, &["clone", "-q", "from", "clone"]);
        let update = Update::new(&clone);
        let check = async || serde_json::from_str::<Value>(update.call("update.check").await.unwrap().get()).unwrap();
        assert_eq!(check().await["available"], false);
        git(&from, &["commit", "-q", "--allow-empty", "-m", "two"]);
        let found = check().await;
        assert_eq!((&found["available"], &found["changes"]), (&json!(true), &json!(["two"])));
        update.call("update.get").await.unwrap();
        assert_eq!(check().await["available"], false);
        assert!(update.call("update.install").await.is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn never_goes_back_to_an_older_one() {
        assert!(!latest().is_newer_than(&Build { commit: "c".into(), date: 30 }));
        assert!(!latest().is_newer_than(&Build { commit: "mine".into(), date: 40 }));
    }
}
