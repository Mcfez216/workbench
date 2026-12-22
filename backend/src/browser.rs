//! `mhde-backend --window`: the app in a browser's window, for systems the
//! window program (window/) isn't for (OpenBSD, FreeBSD, macOS), and anywhere
//! that one can't be built or has a problem.
//!
//! Chromium (on Windows, Edge) opens the page in "app" mode: a plain window
//! with no tabs, no address bar and no bookmarks, with its own profile, so it's
//! a separate program in your window list. Without Chromium, Firefox opens it in
//! a window of its own (that one has its address bar).
//!
//! `--window --check` says which browser it would be, and stops. CPW_BROWSER
//! picks one, and CPW_BROWSER_FLAGS adds options. The backend is a program of
//! its own, which stops about 20 seconds after the window closes. Starting this
//! again while it's running opens another window on the same backend.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::paths::{home, name, text};
use crate::system;

struct Browser {
    program: PathBuf,
    firefox: bool,
}

pub fn open(root: &Path, only_check: bool) -> Result<(), String> {
    let browser = pick();
    if only_check {
        let b = browser.map_err(|e| format!("no window: {e} ({})", hint()))?;
        println!("{}: {}", if b.firefox { "firefox" } else { "chromium" }, b.program.display());
        println!("{} {}", name(&b.program), arguments(&b, "URL").join(" "));
        return Ok(());
    }
    let url = match running() {
        Some(url) => url,
        None => start(root)?,
    };
    let b = match browser {
        Ok(b) => b,
        Err(e) => {
            if *system::WSL {
                // your Windows browser
                let _ = quiet(&mut Command::new("wslview")).arg(&url).spawn();
            }
            println!("{e}: {}\nMeanwhile, open this in any browser:\n  {url}", hint());
            return Ok(());
        }
    };
    if !b.firefox {
        let _ = fs::create_dir_all(profile());
    }
    println!("MHDE: a {} window ({}).", if b.firefox { "Firefox" } else { "Chromium app" }, b.program.display());
    let ran = quiet(&mut Command::new(&b.program)).args(arguments(&b, &url)).status();
    ran.map(drop).map_err(|e| format!("{}: {e}\nOpen this in a browser instead:\n  {url}", b.program.display()))
}

fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

// ---- which browser --------------------------------------------------------

fn pick() -> Result<Browser, String> {
    let is_firefox = |p: &Path| ["fox", "wolf"].iter().any(|n| name(p).to_lowercase().contains(n));
    if let Some(want) = std::env::var("CPW_BROWSER").ok().filter(|b| !b.is_empty()) {
        let program = find(&want).ok_or(format!("CPW_BROWSER is {want}, which isn't there"))?;
        return Ok(Browser { firefox: is_firefox(&program), program });
    }
    let program = candidates().iter().find_map(|b| find(b)).ok_or("No Chromium or Firefox found")?;
    Ok(Browser { firefox: is_firefox(&program), program })
}

/// Chromium first, under all its names (OpenBSD's package calls it "chrome")
fn candidates() -> Vec<String> {
    let mut all: Vec<String> = vec![];
    if cfg!(windows) {
        // not on PATH there; Edge is part of Windows
        let roots: Vec<String> = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].iter().filter_map(|v| std::env::var(v).ok()).collect();
        for b in [r"Microsoft\Edge\Application\msedge.exe", r"Google\Chrome\Application\chrome.exe", r"Mozilla Firefox\firefox.exe"] {
            all.extend(roots.iter().map(|r| format!(r"{r}\{b}")));
        }
        return all;
    }
    all.extend(["chrome", "chromium", "chromium-browser", "ungoogled-chromium", "iridium", "google-chrome", "brave-browser"].map(String::from));
    if cfg!(target_os = "macos") {
        all.extend(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium"].map(String::from));
    }
    all.extend(["firefox", "firefox-esr", "librewolf", "/Applications/Firefox.app/Contents/MacOS/firefox"].map(String::from));
    all
}

/// On PATH, or where packages go even if a launcher's PATH is short
fn find(cmd: &str) -> Option<PathBuf> {
    if Path::new(cmd).components().count() > 1 {
        return Some(PathBuf::from(cmd)).filter(|p| p.is_file());
    }
    system::which(cmd).or_else(|| ["/usr/local/bin", "/usr/bin"].iter().map(|d| Path::new(d).join(cmd)).find(|p| p.is_file()))
}

fn hint() -> &'static str {
    match system::NAME.as_str() {
        "openbsd" => "doas pkg_add chromium",
        "freebsd" => "doas pkg install chromium   (or sudo)",
        _ => "install Chromium (or Firefox) with your package manager",
    }
}

/// Chromium on OpenBSD can only see a few folders (unveil), ~/.config/chromium
/// among them, so the app's profile goes inside that one
fn profile() -> PathBuf {
    if *system::NAME == "openbsd" { folder("XDG_CONFIG_HOME", ".config").join("chromium").join("cpp-path-workbench") } else { state_dir().join("window-profile") }
}

fn folder(set: &str, usual: &str) -> PathBuf {
    std::env::var_os(set).filter(|d| !d.is_empty()).map_or_else(|| home().join(usual), PathBuf::from)
}
fn state_dir() -> PathBuf {
    folder("XDG_STATE_HOME", if cfg!(windows) { r".local\state" } else { ".local/state" }).join("cpp-path-workbench")
}

fn arguments(b: &Browser, url: &str) -> Vec<String> {
    let extra = std::env::var("CPW_BROWSER_FLAGS").unwrap_or_default();
    let mut all: Vec<String> = extra.split_whitespace().map(String::from).collect();
    if b.firefox {
        all.extend(["--new-window".into(), url.into()]);
    } else {
        all.extend([format!("--app={url}"), format!("--user-data-dir={}", text(&profile()))]);
        all.extend(["--class=cpp-path-workbench", "--no-first-run", "--no-default-browser-check", "--disable-features=Translate", "--window-size=1440,900"].map(String::from));
    }
    all
}

// ---- the backend behind it --------------------------------------------------

fn note() -> PathBuf {
    state_dir().join("window-backend.json")
}

/// The page of a backend that's already running
fn running() -> Option<String> {
    let noted: Value = serde_json::from_str(&fs::read_to_string(note()).ok()?).ok()?;
    let url = noted["url"].as_str()?;
    answers(url).then(|| url.to_string())
}

/// http://127.0.0.1:PORT/?t=TOKEN: is it there, and does it know this token?
fn answers(url: &str) -> bool {
    let ask = || -> Option<bool> {
        let (host, path) = url.strip_prefix("http://")?.split_once('/')?;
        let wait = Duration::from_millis(1500);
        let mut s = TcpStream::connect_timeout(&host.parse::<SocketAddr>().ok()?, wait).ok()?;
        s.set_read_timeout(Some(wait)).ok()?;
        write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").ok()?;
        let mut status = [0; 12];
        s.read_exact(&mut status).ok()?;
        Some(status.ends_with(b" 200"))
    };
    ask().unwrap_or(false)
}

/// This program again, as the backend. It isn't stopped with this one: it waits
/// for its windows to close.
fn start(root: &Path) -> Result<String, String> {
    let state = state_dir();
    fs::create_dir_all(&state).map_err(|e| format!("{}: {e}", state.display()))?;
    let (log, address) = (state.join("window.log"), state.join(format!("url-{}", std::process::id())));
    let _ = fs::remove_file(&address);
    let log_to = || File::options().create(true).append(true).open(&log).map_or(Stdio::null(), Stdio::from);
    let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    cmd.arg("--root").arg(root).current_dir(root).stdin(Stdio::null()).stdout(log_to()).stderr(log_to()).env("CPW_URL_FILE", &address);
    if std::env::var_os("CPW_EXIT_WHEN_CLOSED").is_none_or(|v| v.is_empty()) {
        cmd.env("CPW_EXIT_WHEN_CLOSED", "20");
    }
    // Ctrl+C in the terminal this was started from isn't for it
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    // a hidden console, which the compilers it runs share
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, system::NO_CONSOLE);
    let mut child = cmd.spawn().map_err(|e| format!("The backend didn't start: {e}"))?;

    let until = Instant::now() + Duration::from_secs(15);
    let url = loop {
        let url = fs::read_to_string(&address).unwrap_or_default();
        if !url.is_empty() {
            break url;
        }
        let ended = child.try_wait().ok().flatten();
        if ended.is_some() || Instant::now() > until {
            let how = ended.map_or("no answer in 15 seconds".into(), |s| s.to_string());
            return Err(format!("The backend didn't start ({how}). See {}", log.display()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = fs::remove_file(&address);
    private(&note(), &json!({ "pid": child.id(), "url": url }).to_string()).map_err(|e| format!("{}: {e}", note().display()))?;
    Ok(url)
}

/// The address has the token in it, so only you may read it
fn private(file: &Path, text: &str) -> std::io::Result<()> {
    let _ = fs::remove_file(file);
    let mut how = File::options();
    how.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
    how.open(file)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_window_or_an_ordinary_one() {
        let of = |firefox| arguments(&Browser { program: "x".into(), firefox }, "http://127.0.0.1:1/?t=a").join(" ");
        assert!(of(false).contains("--app=http://127.0.0.1:1/?t=a --user-data-dir="));
        assert!(of(true).ends_with("--new-window http://127.0.0.1:1/?t=a"));
        assert!(!answers("http://127.0.0.1:1/?t=a") && !answers("nonsense"));
    }
}
