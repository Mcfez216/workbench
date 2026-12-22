//! Which project a file belongs to: a Cargo one, or a CMake one.

use std::fs;
use std::path::{Path, PathBuf};

use crate::paths::home;

/// The folder a file is in, or the folder itself
fn folder(p: &Path) -> &Path {
    if p.is_dir() { p } else { p.parent().unwrap_or(p) }
}

/// The nearest folder with a Cargo.toml, looking no further up than your home
pub fn cargo(p: &Path) -> Option<PathBuf> {
    let home = home();
    for d in folder(p).ancestors() {
        if d.join("Cargo.toml").exists() {
            return Some(d.into());
        }
        if d == home {
            break;
        }
    }
    None
}

/// The top of the chain of folders that each have a CMakeLists.txt. A file in
/// a build folder (a library CMake fetched, say) belongs to the project that
/// folder was made for.
pub fn cmake(p: &Path) -> Option<PathBuf> {
    let mut found = None;
    for d in folder(p).ancestors() {
        if let Some(made_for) = cache_value(d, "CMAKE_HOME_DIRECTORY").map(PathBuf::from).filter(|h| h.join("CMakeLists.txt").exists()) {
            return Some(made_for);
        }
        if d.join("CMakeLists.txt").exists() {
            found = Some(d.into());
        } else if found.is_some() {
            break;
        }
    }
    found
}

/// A value from a build folder's CMakeCache.txt: `KEY:TYPE=value`
pub fn cache_value(build: &Path, key: &str) -> Option<String> {
    let cache = fs::read_to_string(build.join("CMakeCache.txt")).ok()?;
    cache.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_once('=').map(|(_, v)| v.to_string()))
}
