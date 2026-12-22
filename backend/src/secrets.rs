//! Passwords, for mail and IRC. Never in a file of ours that could be read:
//!
//! - Linux: the desktop's keyring, through secret-tool. The mail password has
//!   the same name there as in the vault's neomuttrc (service neomutt, user
//!   your address), so one you stored for NeoMutt works here.
//! - Windows: a file per password, encrypted for your account (DPAPI) by
//!   PowerShell's SecureString. The password goes there and back on stdin and
//!   stdout, never on a command line, where other programs could see it.
//!
//! "Not stored yet" (None) and "no keyring is running" (an error, and the usual
//! one in WSL) are different things.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

use crate::files::failed;
use crate::paths::data_dir;
use crate::system;

const STORE: &str = "$s = [Console]::In.ReadToEnd(); $e = ConvertFrom-SecureString (ConvertTo-SecureString $s -AsPlainText -Force); [IO.File]::WriteAllText($env:CPW_SECRET_FILE, $e)";
const LOOKUP: &str = "$e = [IO.File]::ReadAllText($env:CPW_SECRET_FILE).Trim(); $b = [Runtime.InteropServices.Marshal]::SecureStringToBSTR((ConvertTo-SecureString $e)); try { [Console]::Out.Write([Runtime.InteropServices.Marshal]::PtrToStringBSTR($b)) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($b) }";

pub async fn lookup(service: &str, user: &str) -> Result<Option<String>, String> {
    let r = if system::windows() {
        let file = windows_file(service, user);
        if !file.exists() {
            return Ok(None);
        }
        powershell(LOOKUP, file, "", "read").await?
    } else {
        let r = run(Command::new("secret-tool"), &["lookup", "service", service, "user", user], "").await.map_err(|_| missing())?;
        if !r.ok {
            return if r.err.trim().is_empty() { Ok(None) } else { Err(keyring_trouble(&r.err)) };
        }
        r.out
    };
    Ok(Some(r.strip_suffix('\n').unwrap_or(&r).to_string()).filter(|p| !p.is_empty()))
}

pub async fn store(service: &str, user: &str, secret: &str, label: &str) -> Result<(), String> {
    if system::windows() {
        let file = windows_file(service, user);
        let dir = file.parent().unwrap_or(&file);
        std::fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;
        return powershell(STORE, file, secret, "store").await.map(drop);
    }
    let r = run(Command::new("secret-tool"), &["store", &format!("--label={label}"), "service", service, "user", user], secret).await.map_err(|_| missing())?;
    match r.ok {
        true => Ok(()),
        false if r.err.trim().is_empty() => Err("secret-tool store failed".into()),
        false => Err(keyring_trouble(&r.err)),
    }
}

struct Ran {
    ok: bool,
    out: String,
    err: String,
}

async fn run(mut c: Command, args: &[&str], input: &str) -> std::io::Result<Ran> {
    c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = c.spawn()?;
    let mut stdin = child.stdin.take();
    if let Some(stdin) = &mut stdin {
        let _ = stdin.write_all(input.as_bytes()).await;
    }
    drop(stdin);
    // the keyring may be asking you to unlock it
    let r = timeout(Duration::from_secs(120), child.wait_with_output()).await??;
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    Ok(Ran { ok: r.status.success(), out: text(r.stdout), err: text(r.stderr) })
}

/// Named by a hash: your address isn't in the name
fn windows_file(service: &str, user: &str) -> PathBuf {
    let hash: String = Sha256::digest(format!("{service}\0{user}")).iter().take(16).map(|b| format!("{b:02x}")).collect();
    data_dir().join("secrets").join(format!("{hash}.dpapi"))
}

async fn powershell(script: &str, file: PathBuf, input: &str, doing: &str) -> Result<String, String> {
    let wrong = |why: &str| format!("Windows couldn't {doing} the password: {why}");
    let mut c = system::powershell();
    c.env("CPW_SECRET_FILE", file);
    let r = run(c, &["-Command", script], input).await.map_err(|e| wrong(&e.to_string()))?;
    if r.ok { Ok(r.out) } else { Err(wrong(r.err.trim().lines().next().unwrap_or("PowerShell failed"))) }
}

fn missing() -> String {
    format!("secret-tool is missing: {}", system::install_hint("secret-tool"))
}

fn keyring_trouble(said: &str) -> String {
    let said = said.trim().lines().next().unwrap_or_default();
    let said = said.strip_prefix("secret-tool:").unwrap_or(said).trim();
    if *system::WSL {
        let line = system::install_line(&["gnome-keyring", "libsecret-tools", "dbus-x11"]);
        return format!("No keyring is answering in WSL (secret-tool: {said}). Install one: {line} (scripts/setup-ubuntu.sh does this), then run \"wsl --shutdown\" in PowerShell, open Ubuntu again and retry. The first time, a window should ask you to choose a password for the new keyring.");
    }
    format!("No keyring is answering (secret-tool: {said}). Passwords need GNOME Keyring (or another Secret Service) running in your desktop session.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_gives_nothing_away() {
        // the same names as before the move to Rust: stored passwords are still found
        let f = windows_file("neomutt", "jo@example.org");
        assert_eq!(crate::paths::name(&f), "e2c1cfec34ee141c7c02cef7bd8b10ef.dpapi");
        assert!(keyring_trouble("secret-tool: Cannot autolaunch D-Bus\nmore").contains("(secret-tool: Cannot autolaunch D-Bus)"));
    }

    #[test]
    #[cfg(windows)]
    fn windows_keeps_one_and_gives_it_back() {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            store("mhde-test", "you", "pass wörd $'\"", "").await.unwrap();
            assert_eq!(lookup("mhde-test", "you").await.unwrap().as_deref(), Some("pass wörd $'\""));
            std::fs::remove_file(windows_file("mhde-test", "you")).unwrap();
            assert_eq!(lookup("mhde-test", "you").await.unwrap(), None);
        });
    }
}
