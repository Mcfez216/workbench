//! Learning by doing: the exercises, "Build a real thing", "Predict the
//! output", the judge and code coverage. What's in them is in `learn/`, as
//! TOML, and becomes part of this program.

mod coverage;
mod drills;
mod exercises;
mod harness;
mod judge;
mod tracks;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::build::Builder;
use crate::files::failed;
use crate::paths::{data_dir, expand, tidy};
use crate::rpc::{Answer, answer};

pub struct Learn {
    builder: Arc<Builder>,
    /// Held while a progress file is read and written again
    progress: Mutex<()>,
}

impl Learn {
    pub fn new(builder: Arc<Builder>) -> Self {
        Learn { builder, progress: Mutex::default() }
    }

    pub fn answers(method: &str) -> bool {
        ["exercises.", "progress.", "tracks.", "drills.", "cp.", "coverage."].iter().any(|group| method.starts_with(group))
    }

    pub async fn call(&self, method: &str, params: &str) -> Answer {
        let p: Value = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        answer(match method.split_once('.') {
            Some(("exercises" | "progress", _)) => self.exercises(method, &p).await?,
            Some(("tracks", _)) => self.tracks(method, &p).await?,
            Some(("cp", _)) => self.judge(method, &p).await?,
            Some(("coverage", "run")) => self.coverage(&p).await?,
            Some(("drills", "list")) => drills::list(),
            Some(("drills", "run")) => self.drill(&p).await?,
            _ => return Err(format!("Unknown method {method}")),
        })
    }
}

/// The path in a window's question
fn path(p: &Value, key: &str) -> Option<PathBuf> {
    p[key].as_str().filter(|s| !s.is_empty()).map(|s| tidy(&expand(s)))
}

/// One of the TOML files. The tests read them all, so it can't fail later.
fn parsed<T: DeserializeOwned>(toml: &str) -> T {
    toml::from_str(toml).unwrap_or_else(|e| panic!("in learn/: {e}"))
}

/// A file of ours in the data folder; an empty one if it's missing or damaged
fn load<T: DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
/// Written beside it first, so a crash can't leave half of one
fn save(file: &Path, what: &impl Serialize) -> Result<(), String> {
    let dir = file.parent().unwrap_or(file);
    std::fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;
    let tmp = file.with_extension("json.tmp");
    crate::build::write(&tmp, &serde_json::to_string_pretty(what).map_err(|e| e.to_string())?)?;
    std::fs::rename(&tmp, file).map_err(failed("rename", &tmp))
}
fn data(folder: &str, file: &str) -> PathBuf {
    data_dir().join(folder).join(file)
}

/// Short, and always the same for the same text
fn sha1(text: &str) -> String {
    Sha1::digest(text).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Output compared the way judges do: word by word, so spaces and newlines
/// don't matter, and with a little room in fractions (0.333333, 0.3333333)
fn same(out: &str, expected: &str) -> bool {
    let close = |a: &str, b: &str| {
        let fraction = a.contains(['.', 'e', 'E']) || b.contains(['.', 'e', 'E']);
        let numbers = a.parse::<f64>().ok().zip(b.parse::<f64>().ok()).filter(|(x, y)| fraction && x.is_finite() && y.is_finite());
        numbers.is_some_and(|(x, y)| (x - y).abs() <= 1e-6 * y.abs().max(1.0))
    };
    let (mut a, mut b) = (out.split_whitespace(), expected.split_whitespace());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if x == y || close(x, y) => {}
            _ => return false,
        }
    }
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn signal_name(signal: i32) -> String {
    match signal {
        4 => "SIGILL".into(),
        5 => "SIGTRAP".into(),
        6 => "SIGABRT".into(),
        7 => "SIGBUS".into(),
        8 => "SIGFPE".into(),
        9 => "SIGKILL".into(),
        11 => "SIGSEGV".into(),
        13 => "SIGPIPE".into(),
        15 => "SIGTERM".into(),
        n => format!("signal {n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_compared_like_a_judge() {
        assert!(same("1 2\n\n3  \n", "1\n2 3"));
        assert!(same("0.3333333", "0.333333"));
        assert!(same("1e-9", "0.0"));
        assert!(!same("1", "2"));
        assert!(!same("1000001", "1000000"), "whole numbers have to be exact");
        assert!(!same("1 2", "1"));
        assert!(!same("inf", "1.0"));
    }
}
