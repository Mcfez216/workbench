//! Settings: `config.get`, `config.save`, and the course vaults that come with
//! the app. They live in ~/.config/cpp-path-workbench/config.json; passwords
//! never do.
//!
//! A settings file from an older version has fewer things in it, and one from
//! a newer version more. So settings stay JSON here instead of becoming a
//! struct: what's missing gets its default, what's unknown is kept.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::files::{copy_missing, failed};
use crate::paths::{self, config_dir, expand, home, text, tidy};
use crate::system;

pub struct Config {
    /// The app's folder, with the course vaults in vaults/
    root: PathBuf,
    now: Mutex<Value>,
}

/// A notes vault in Settings
#[derive(Clone, Serialize, PartialEq)]
pub struct Vault {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Serialize)]
pub struct Installed {
    name: String,
    path: String,
    copied: u32,
    kept: u32,
}

pub fn file() -> PathBuf {
    config_dir().join("config.json")
}

impl Config {
    pub fn load(root: &Path) -> Self {
        let saved: Value = fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let config = Config { root: root.to_path_buf(), now: Mutex::new(tidied(merged(defaults(root), &saved))) };
        if config.vaults().is_empty() && saved["vaults"].is_null() && saved["vault"].is_null() {
            config.first_vaults(saved);
        }
        config
    }

    /// The defaults, whatever is saved
    #[cfg(test)]
    pub fn usual() -> Self {
        Config { root: PathBuf::new(), now: Mutex::new(defaults(Path::new(""))) }
    }

    /// The first start: the vault you have already, or else the course vaults,
    /// copied to ~/Notes. (The app's own copy doesn't count: an update replaces
    /// it.) Removing them in Settings later sticks.
    fn first_vaults(&self, saved: Value) {
        let vaults = if let Some(found) = system::find_folder_with("CPP Start Here.md", &self.root) {
            json!([{ "path": text(&found), "name": paths::name(&found) }])
        } else if std::env::var_os("CPW_NO_BUNDLED_VAULTS").is_none_or(|v| v.is_empty()) {
            match self.install_vaults() {
                Ok(got) if !got.is_empty() => got.iter().map(|v| json!({ "path": v.path, "name": v.name })).collect(),
                _ => return,
            }
        } else {
            return;
        };
        let mut next = self.get();
        next["vaults"] = vaults.clone();
        *self.now.lock().unwrap() = tidied(next);
        let mut keep = saved.as_object().cloned().unwrap_or_default();
        keep.insert("vaults".into(), vaults);
        let _ = write(&keep.into());
    }

    pub fn get(&self) -> Value {
        self.now.lock().unwrap().clone()
    }

    /// One setting: `text("/build/compiler")`, or "" if it isn't text
    pub fn text(&self, pointer: &str) -> String {
        self.now.lock().unwrap().pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_string()
    }

    /// The vaults in Settings, in order
    pub fn vaults(&self) -> Vec<Vault> {
        let now = self.now.lock().unwrap();
        now["vaults"].as_array().into_iter().flatten().filter_map(|v| Some(Vault { path: tidy(&expand(v["path"].as_str()?)), name: v["name"].as_str()?.into() })).collect()
    }

    pub fn save(&self, next: &Value) -> Result<Value, String> {
        let mut next = next.clone();
        // "vaults" is the real list; the old "vault" only counts without it
        if let Some(first) = next["vaults"].as_array().map(|v| v.first().cloned()) {
            next["vault"] = first.map(|v| if v["path"].is_null() { v } else { v["path"].clone() }).unwrap_or_default();
        }
        let next = tidied(merged(defaults(&self.root), &next));
        // held while writing, so that two windows saving at once take turns
        let mut now = self.now.lock().unwrap();
        *now = next.clone();
        write(&next)?;
        Ok(next)
    }

    /// Copy the course vaults out to where you have them, or to ~/Notes. A
    /// file that's there already is never replaced: your edits stay yours.
    fn install_vaults(&self) -> Result<Vec<Installed>, String> {
        let mine = self.vaults();
        let Ok(all) = fs::read_dir(self.root.join("vaults")) else { return Ok(vec![]) };
        let mut names: Vec<_> = all.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
        names.sort();
        let one = |name: String| {
            let to = mine.iter().rfind(|v| v.name == name).map_or_else(|| home().join("Notes").join(&name), |v| v.path.clone());
            let (copied, kept) = copy_missing(&self.root.join("vaults").join(&name), &to)?;
            Ok(Installed { name, path: text(&to), copied, kept })
        };
        names.into_iter().map(one).collect()
    }

    /// "Get new course notes": the notes an update brought. A course vault you
    /// don't have yet is added to Settings.
    pub fn update_course(&self) -> Result<Vec<Installed>, String> {
        let got = self.install_vaults()?;
        let mine = self.vaults();
        let new: Vec<Value> = got.iter().filter(|g| !mine.iter().any(|v| v.name == g.name)).map(|g| json!({ "path": g.path, "name": g.name })).collect();
        if !new.is_empty() {
            let mut next = self.get();
            next["vaults"].as_array_mut().expect("tidied() makes it a list").extend(new);
            self.save(&next)?;
        }
        Ok(got)
    }
}

/// In one step: a crash halfway leaves the old file
fn write(settings: &Value) -> Result<(), String> {
    let (dir, file) = (config_dir(), file());
    let tmp = file.with_extension("json.tmp");
    fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
    let _ = fs::remove_file(&tmp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())? + "\n";
    options.open(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())).map_err(failed("open", &tmp))?;
    fs::rename(&tmp, &file).map_err(failed("rename", &file))
}

/// `over` on top of `base`, inside objects too
fn merged(mut base: Value, over: &Value) -> Value {
    if let (Some(b), Some(o)) = (base.as_object_mut(), over.as_object()) {
        for (k, v) in o {
            let v = match b.get(k) {
                Some(old) if old.is_object() && v.is_object() => merged(old.clone(), v),
                _ => v.clone(),
            };
            b.insert(k.clone(), v);
        }
    }
    base
}

/// Lists cleaned up: no blanks, no vault twice, and each with a name.
/// Settings from before there could be several vaults have one in "vault".
fn tidied(mut c: Value) -> Value {
    let list = c["vaults"].as_array().cloned().unwrap_or_default();
    let list = if list.is_empty() { vec![c["vault"].clone()] } else { list };
    let (mut seen, mut vaults) = (vec![], vec![]);
    for v in list {
        let Some(path) = v.as_str().or(v["path"].as_str()).map(str::trim).filter(|p| !p.is_empty()) else { continue };
        let real = tidy(&expand(path));
        if seen.contains(&real) {
            continue;
        }
        let name = v["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| paths::name(&real), String::from);
        vaults.push(json!({ "path": path, "name": name }));
        seen.push(real);
    }
    c["vault"] = vaults.first().map_or(Value::Null, |v| v["path"].clone());
    c["vaults"] = vaults.into();
    c["folders"] = c["folders"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::trim).filter(|f| !f.is_empty())).collect();
    if !matches!(c["language"].as_str(), Some("c" | "cpp" | "rust")) {
        c["language"] = "cpp".into();
    }
    c
}

fn defaults(root: &Path) -> Value {
    // where you copied the vault's _code: ~/cpp-path as it says, or next to this app
    let near = root.parent().unwrap_or(root).join("cpp-path");
    let workspace = [home().join("cpp-path"), near, home().join("src")].into_iter().find(|p| p.is_dir()).unwrap_or_else(home);
    let (compiler, c_compiler) = system::default_compilers();
    let jobs = std::thread::available_parallelism().map_or(1, |n| n.get());
    let parts = [
        json!({
            "theme": "blue",
            // soft or vga colours; the vga or a modern font in the retro
            // themes; C light blue, C++ blue, Rust orange
            "look": { "palette": "soft", "retroFont": "vga", "langColours": false },
            // what new files, the sandbox and the judge start as
            "language": "cpp",
            "keymap": "vim",
            "fontSize": 16,
            "workspace": text(&workspace),
            // more folders shown in Files next to the workspace
            "folders": [],
            // the old setting for one vault, kept the same as vaults[0]
            "vault": null,
            // [{ path, name }]: every notes vault shown in Guides
            "vaults": [],
            // followFile: the language switch follows the tab in front.
            // banned: underline gets, strcpy... columnMark: a line after column 100
            "editor": { "autosave": false, "wrap": false, "snippets": true, "banned": true, "followFile": false, "columnMark": false },
            "exercisesDir": "~/workbench-exercises",
        }),
        json!({
            // calmer, for ADHD and autistic brains (and everyone else)
            "comfort": {
                "reduceMotion": false,
                "quiet": false,          // messages wait in the inbox
                "readingFont": "mono",   // mono | readable
                "spacing": "normal",     // normal | relaxed
                "breakReminder": 0,      // minutes; 0: never
                "whereOnStart": true,    // "Where was I?" after a while away
            },
            "focus": { "minutes": 25, "breakMinutes": 5 },
            "build": {
                "buildType": "Debug",
                "jobs": jobs,
                "compiler": compiler,    // for single files, the sandbox and the judge
                "std": "c++20",
                "cCompiler": c_compiler,
                "cStd": "c17",
                "rustEdition": "2024",
                "sandboxFlags": ["-Wall", "-Wextra", "-Wpedantic", "-g", "-O0", "-fsanitize=address,undefined", "-fno-omit-frame-pointer"],
            },
            "judge": { "timeLimitMs": 2000, "flags": ["-O2", "-Wall"] },
            // empty: your .clang-tidy file, or clang-tidy's own choice
            "tidy": { "checks": "" },
            "rustAnalyzer": true,
            "clangd": { "enabled": true, "command": "clangd", "args": ["--background-index", "--clang-tidy", "--header-insertion=never", "--completion-style=detailed", "--function-arg-placeholders=false"] },
        }),
        json!({
            "irc": {
                "host": "irc.libera.chat", "port": 6697, "tls": true,
                "nick": "", "username": "", "realname": "",
                // none | sasl (account, and password in the keyring) | certfp
                "login": "none", "account": "", "certFile": "",
                "channels": ["#c++-basic"],
                "autoConnect": false,
            },
            "mail": {
                "name": "", "address": "",
                "imapHost": "imap.gmail.com", "imapPort": 993,
                "smtpHost": "smtp.gmail.com", "smtpPort": 465,
                // shared with NeoMutt, if you use it
                "keyringService": "neomutt",
                "folders": ["INBOX"],
                "fetchCount": 200,
            },
            // look for a newer MHDE now and then (update.rs)
            "updates": { "check": true },
            // auto (a Windows window under WSL) | app
            "music": { "url": "https://music.youtube.com/", "where": "auto" },
        }),
    ];
    // (three, because json! gives up on one that long)
    parts.into_iter().flat_map(|p| if let Value::Object(o) = p { o } else { Map::new() }).collect::<Map<_, _>>().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_gets_its_default_and_what_is_unknown_stays() {
        let c = merged(defaults(Path::new("/app")), &json!({ "build": { "jobs": 3 }, "fromTheFuture": [1], "look": null }));
        assert_eq!(c["build"]["jobs"], 3);
        assert_eq!(c["build"]["cStd"], "c17");
        assert_eq!(c["fromTheFuture"], json!([1]));
        assert_eq!(c["look"], Value::Null);
    }

    #[test]
    #[cfg(unix)]
    fn vaults_are_tidied() {
        let c = tidied(json!({ "vaults": ["/a/One", { "path": " /a/One/ " }, { "path": "" }, { "path": "/b", "name": " Mine " }], "folders": ["", " /x "], "language": "cobol" }));
        assert_eq!(c["vaults"], json!([{ "path": "/a/One", "name": "One" }, { "path": "/b", "name": "Mine" }]));
        assert_eq!((&c["vault"], &c["folders"], &c["language"]), (&json!("/a/One"), &json!(["/x"]), &json!("cpp")));
        assert_eq!(tidied(json!({ "vault": "~/Notes/Old" }))["vaults"], json!([{ "path": "~/Notes/Old", "name": "Old" }]));
    }
}
