//! Where things are, and the differences between systems. The same rules as
//! server/config.js and server/platform.js.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// Where the app keeps its own data. The name is the app's first one: changing
/// it would lose everybody's progress.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    base.unwrap_or_else(|| home().join(".local").join("share")).join("cpp-path-workbench")
}

/// Where Settings are kept
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    base.unwrap_or_else(|| home().join(".config")).join("cpp-path-workbench")
}

/// ~ is your home folder
pub fn expand(p: &str) -> PathBuf {
    if p == "~" {
        home()
    } else if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        home().join(rest)
    } else {
        PathBuf::from(p)
    }
}

/// A path from the window: ~ is your home folder, and it must be absolute
pub fn abs(p: &str) -> Result<PathBuf, String> {
    let full = expand(p);
    // has_root, not is_absolute: on Windows Node also takes \folder
    if !full.has_root() {
        return Err(format!("Not an absolute path: {p}"));
    }
    Ok(tidy(&full))
}

/// Work out . and .. on paper, without looking at the disk
pub fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop(); // at the root this does nothing, as it should
            }
            c => out.push(c),
        }
    }
    out
}

/// A path as text. The window can only show text; a name that isn't UTF-8
/// (rare, but Linux allows it) gets replacement characters, as in Node.
pub fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// How a failure to start a program is worded (Node's way)
pub fn not_started(cmd: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => format!("spawn {cmd} ENOENT"),
        std::io::ErrorKind::PermissionDenied => format!("spawn {cmd} EACCES"),
        _ => format!("spawn {cmd}: {e}"),
    }
}

/// The last part of a path, for messages
pub fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Windows: C:\Users\you becomes C:/Users/you, wherever a whole one-line value
/// is a path. File contents are left alone.
pub fn forward_slashes(v: &mut Value) {
    match v {
        Value::String(s) => {
            let b = s.as_bytes();
            let path = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
            if path && !s.contains(['\n', '\r']) {
                *s = s.replace('\\', "/");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(forward_slashes),
        Value::Object(o) => o.values_mut().for_each(forward_slashes),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn paths_from_the_window() {
        assert_eq!(abs("/a/./b/../c/").unwrap(), Path::new("/a/c"));
        assert_eq!(abs("/../../etc").unwrap(), Path::new("/etc"));
        assert_eq!(abs("~").unwrap(), home());
        assert_eq!(abs("~/x").unwrap(), home().join("x"));
        assert_eq!(abs("a/b").unwrap_err(), "Not an absolute path: a/b");
        assert!(abs("").is_err());
    }

    #[test]
    fn slashes() {
        let mut v = serde_json::json!({ "a": ["C:\\x\\y", "a\\b", "C:\\x\nC:\\y"] });
        forward_slashes(&mut v);
        assert_eq!(v, serde_json::json!({ "a": ["C:/x/y", "a\\b", "C:\\x\nC:\\y"] }));
    }
}
