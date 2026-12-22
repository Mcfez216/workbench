//! `app.info`, and music in a Windows window under WSL.

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::paths::{data_dir, home};
use crate::rpc::{Answer, answer};
use crate::{config, system};

pub fn info(root: &Path) -> Answer {
    let read = |file: &str| -> Value { fs::read_to_string(root.join(file)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() };
    answer(json!({
        "version": read("package.json")["version"],
        "home": home(), "configFile": config::file(), "dataDir": data_dir(),
        "platform": if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { std::env::consts::OS },
        // the ready-made download says what it was made from
        "build": read("build.json"),
        "distro": system::info(),
        "appParent": root.parent(),
    }))
}

/// YouTube Music in a window of Microsoft Edge without tabs or address bar,
/// playing through Windows' own sound
pub async fn music_in_windows(params: &str) -> Answer {
    static MUSIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^https://(music|www)\.youtube\.com/[A-Za-z0-9_\-./?=%#]*$").unwrap());
    if !*system::WSL {
        return Err("Only under WSL".into());
    }
    let p: Value = serde_json::from_str(params).map_err(|e| e.to_string())?;
    let url = p["url"].as_str().filter(|u| !u.is_empty()).unwrap_or("https://music.youtube.com/");
    if !MUSIC.is_match(url) {
        return Err("Not a YouTube Music address".into());
    }
    let mut cmd = Command::new("cmd.exe");
    // from a Windows folder: a Linux one makes it complain about UNC paths
    cmd.args(["/c", "start", "\"\"", "msedge", &format!("--app={url}")]).current_dir("/mnt/c");
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start Edge from WSL: {e}"))?;
    tokio::spawn(async move { child.wait().await });
    answer(true)
}
