//! The backend (backend/): started with the window, and stopped with it.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Backend {
    child: Child,
}

/// Where its page is
#[derive(Debug)]
pub struct Address {
    pub origin: String,
    /// With the token that lets this window in
    pub url: String,
}

/// What to start, and with what
pub struct Parts {
    /// The app's folder: the one with server/ and web/ in it
    pub root: PathBuf,
    /// The Node.js program, for the half that isn't Rust yet
    pub node: PathBuf,
    pub log: PathBuf,
}

impl Parts {
    fn program(&self) -> Result<PathBuf, String> {
        if let Some(p) = std::env::var_os("MHDE_BACKEND_BIN") {
            return Ok(p.into());
        }
        let file = format!("mhde-backend{}", std::env::consts::EXE_SUFFIX);
        let built = ["release", "debug"].map(|kind| self.root.join("backend").join("target").join(kind).join(&file));
        built.into_iter().find(|p| p.is_file()).ok_or("The backend isn't built yet: run \"npm run rust build\" in the app's folder".into())
    }

    /// Returns when it answers, which takes a moment: not for the window's thread
    pub fn start(&self) -> Result<(Backend, Address), String> {
        let program = self.program()?;
        let mut cmd = Command::new(&program);
        cmd.arg("--root").arg(&self.root).arg("--node").arg(&self.node).arg("--child");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(windows)]
        {
            // no console to flash up; what it says goes to the log instead
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
            cmd.stderr(File::create(&self.log).map_or(Stdio::null(), Stdio::from));
        }
        let mut child = cmd.spawn().map_err(|e| format!("Couldn't start {}: {e}", program.display()))?;
        let mut out = BufReader::new(child.stdout.take().expect("piped above"));
        let backend = Backend { child };
        // its first line says where it is, once it's ready
        let mut line = String::new();
        let _ = out.read_line(&mut line);
        let said: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
        match (said["origin"].as_str(), said["url"].as_str()) {
            (Some(origin), Some(url)) => Ok((backend, Address { origin: origin.into(), url: url.into() })),
            _ => Err(format!("The backend stopped while starting.\n\n{}", last_words(&self.log))),
        }
    }
}

fn last_words(log: &Path) -> String {
    let said = File::open(log).map(BufReader::new).map(|f| f.lines().map_while(Result::ok).collect::<Vec<_>>()).unwrap_or_default();
    said[said.len().saturating_sub(12)..].join("\n")
}

impl Drop for Backend {
    /// Closing its stdin tells it to save, end what it started, and stop
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
    }
}
