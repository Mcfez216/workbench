//! `state.get` and `state.set`: small things the window remembers (open tabs,
//! breakpoints, progress), in one JSON file in the data folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::rpc::{Answer, answer};

/// What a value *is* never matters here, so each stays as the JSON it came in
type Values = BTreeMap<String, Box<RawValue>>;

pub struct State {
    file: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    values: Values,
    /// Something changed since the file was last written
    unsaved: bool,
}

#[derive(Deserialize)]
struct Get {
    key: String,
}

impl State {
    pub fn open(file: PathBuf) -> Self {
        // No file yet, or a damaged one: start empty
        let values = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        State { file, inner: Mutex::new(Inner { values, unsaved: false }) }
    }

    pub fn call(self: &Arc<Self>, method: &str, params: &str) -> Answer {
        let key = serde_json::from_str::<Get>(params).map_err(|e| format!("{method}: {e}"))?.key;
        // the other fields, still as JSON ("value": null must stay a null)
        let mut fields: Values = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
        match method {
            "state.get" => {
                let found = self.inner.lock().unwrap().values.get(&key).cloned();
                answer(found.or_else(|| fields.remove("fallback")))
            }
            "state.set" => {
                let mut inner = self.inner.lock().unwrap();
                // JSON has no "undefined": a missing value means forget it
                match fields.remove("value") {
                    Some(v) => inner.values.insert(key, v),
                    None => inner.values.remove(&key),
                };
                if !std::mem::replace(&mut inner.unsaved, true) {
                    self.save_soon();
                }
                answer(true)
            }
            _ => Err(format!("Unknown method {method}")),
        }
    }

    /// Typing in the sandbox saves on every key: wait a moment and write once
    fn save_soon(self: &Arc<Self>) {
        let state = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let _ = tokio::task::spawn_blocking(move || state.save_now()).await;
        });
    }

    pub fn save_now(&self) {
        // Locked while writing, so two saves can't share the temp file
        let mut inner = self.inner.lock().unwrap();
        if !std::mem::take(&mut inner.unsaved) {
            return;
        }
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.file.parent() {
                fs::create_dir_all(dir)?;
            }
            // Through a temp file: a crash never leaves half a file
            let tmp = self.file.with_extension("json.tmp");
            fs::write(&tmp, serde_json::to_vec(&inner.values)?)?;
            fs::rename(&tmp, &self.file)
        };
        if let Err(e) = write() {
            eprintln!("{}: {e}", self.file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn values_come_back_exactly_even_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("mhde-state-{}", std::process::id()));
        let file = dir.join("state.json");
        let s = Arc::new(State::open(file.clone()));
        let get = |s: &Arc<State>, p: &str| s.call("state.get", p).unwrap().get().to_string();

        assert_eq!(get(&s, r#"{"key":"a"}"#), "null");
        assert_eq!(get(&s, r#"{"key":"a","fallback":[1]}"#), "[1]");
        // (on Windows a reply is rewritten for its slashes, which tidies numbers)
        let value = if cfg!(windows) { r#"{"z":1.5,"b":2}"# } else { r#"{"z":1.50,"b":12345678901234567890123}"# };
        s.call("state.set", &format!(r#"{{"key":"a","value":{value}}}"#)).unwrap();
        s.call("state.set", r#"{"key":"n","value":null}"#).unwrap();
        s.save_now();

        let again = Arc::new(State::open(file));
        assert_eq!(get(&again, r#"{"key":"a"}"#), value);
        assert_eq!(get(&again, r#"{"key":"n","fallback":5}"#), "null");
        fs::remove_dir_all(dir).unwrap();
    }
}
