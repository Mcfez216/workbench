//! `files.*`: browse, read, write, create, rename, move to the trash, search,
//! the quick-open index, and copying a vault's code to your workspace.
//!
//! Everything here is ordinary blocking code; `rpc` runs it on a thread where
//! waiting for the disk is fine.

use std::cmp::Ordering;
use std::fs::{self, Metadata};
use std::io::{self, BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::UNIX_EPOCH;

use icu_collator::options::CollatorOptions;
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::paths::{abs, name, text};
use crate::rpc::{Answer, answer};

/// The methods this file answers. (files.counterpart still belongs to
/// server/project.js, so "everything that starts with files." would be wrong.)
pub const METHODS: &[&str] = &[
    "files.copyDir", "files.list", "files.read", "files.write", "files.stat",
    "files.create", "files.rename", "files.trash", "files.index", "files.grep",
];

pub fn call(method: &str, params: &str) -> Answer {
    fn args<T: DeserializeOwned>(method: &str, params: &str) -> Result<T, String> {
        serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))
    }
    match method {
        "files.copyDir" => answer(copy_dir(args(method, params)?)?),
        "files.list" => answer(list(args(method, params)?)?),
        "files.read" => answer(read(args(method, params)?)?),
        "files.write" => answer(write(args(method, params)?)?),
        "files.stat" => answer(stat(args(method, params)?)),
        "files.create" => answer(create(args(method, params)?)?),
        "files.rename" => answer(rename(args(method, params)?)?),
        "files.trash" => answer(trash(args(method, params)?)?),
        "files.index" => answer(index(args(method, params)?)?),
        "files.grep" => answer(grep(args(method, params)?)?),
        _ => Err(format!("Unknown method {method}")),
    }
}

/// An I/O error as Node words it, which is what the window has always shown:
/// "ENOENT: no such file or directory, open '/x'"
pub fn failed<'a>(doing: &'a str, p: &'a Path) -> impl FnOnce(io::Error) -> String + 'a {
    move |e| {
        let what = match e.kind() {
            ErrorKind::NotFound => "ENOENT: no such file or directory",
            ErrorKind::PermissionDenied => "EACCES: permission denied",
            ErrorKind::AlreadyExists => "EEXIST: file already exists",
            ErrorKind::IsADirectory => "EISDIR: illegal operation on a directory",
            ErrorKind::NotADirectory => "ENOTDIR: not a directory",
            ErrorKind::DirectoryNotEmpty => "ENOTEMPTY: directory not empty",
            ErrorKind::StorageFull => "ENOSPC: no space left on device",
            _ => return format!("{e}, {doing} '{}'", text(p)),
        };
        format!("{what}, {doing} '{}'", text(p))
    }
}

/// When a file last changed, in milliseconds, as JavaScript counts time
fn mtime(m: &Metadata) -> f64 {
    let since = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    (since.as_secs() * 1000) as f64 + f64::from(since.subsec_nanos()) / 1e6
}

/// A folder's entries in a steady order (the disk's own order is anything)
fn entries(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut v = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    v.sort_by_key(|e| e.file_name());
    Ok(v)
}

/// Names in the order a person expects: a, B, c, é next to e
pub fn by_name(a: &str, b: &str) -> Ordering {
    static ORDER: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    ORDER.get_or_init(|| order(false)).compare(a, b)
}

/// And 9 before 10
pub fn by_number(a: &str, b: &str) -> Ordering {
    static ORDER: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    ORDER.get_or_init(|| order(true)).compare(a, b)
}

fn order(numbers: bool) -> CollatorBorrowed<'static> {
    let mut wanted = CollatorPreferences::from(icu_locale_core::locale!("en"));
    wanted.numeric_ordering = numbers.then_some(CollationNumericOrdering::True);
    Collator::try_new(wanted, CollatorOptions::default()).expect("the order is compiled in")
}

// ---- browse -----------------------------------------------------------------

#[derive(Deserialize)]
struct List {
    dir: String,
    #[serde(default)]
    hidden: bool,
}

#[derive(Serialize)]
struct Entry {
    name: String,
    path: String,
    #[serde(rename = "type")]
    kind: &'static str,
}

fn list(p: List) -> Result<Vec<Entry>, String> {
    let dir = abs(&p.dir)?;
    let mut out = Vec::new();
    for e in entries(&dir).map_err(failed("scandir", &dir))? {
        let name = e.file_name().to_string_lossy().into_owned();
        if !p.hidden && name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let kind = match e.file_type() {
            Ok(t) if t.is_dir() => "dir",
            Ok(t) if t.is_file() => "file",
            // a link shows as whatever it leads to
            Ok(t) if t.is_symlink() => if path.is_dir() { "dir" } else { "file" },
            _ => "other",
        };
        out.push(Entry { name, path: text(&path), kind });
    }
    // folders first
    out.sort_by(|a, b| (b.kind == "dir").cmp(&(a.kind == "dir")).then_with(|| by_name(&a.name, &b.name)));
    Ok(out)
}

#[derive(Deserialize)]
struct OneFile {
    file: String,
}

fn stat(p: OneFile) -> serde_json::Value {
    match abs(&p.file).ok().and_then(|f| fs::metadata(f).ok()) {
        Some(m) => json!({ "exists": true, "type": if m.is_dir() { "dir" } else { "file" }, "mtime": mtime(&m), "size": m.len() }),
        None => json!({ "exists": false }),
    }
}

// ---- read and write ---------------------------------------------------------

const MAX_READ: u64 = 8 * 1024 * 1024;

#[derive(Serialize)]
struct Contents {
    file: String,
    text: String,
    mtime: f64,
}

fn read(p: OneFile) -> Result<Contents, String> {
    let f = abs(&p.file)?;
    let meta = fs::metadata(&f).map_err(failed("stat", &f))?;
    if meta.len() > MAX_READ {
        return Err(format!("{} is {:.0} MB, too big to open here", name(&f), meta.len() as f64 / 1e6));
    }
    let bytes = fs::read(&f).map_err(failed("open", &f))?;
    // text files don't have zero bytes; programs and pictures have them early
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Err(format!("{} looks like a binary file", name(&f)));
    }
    Ok(Contents { file: text(&f), text: String::from_utf8_lossy(&bytes).into_owned(), mtime: mtime(&meta) })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Write {
    file: String,
    text: String,
    /// When the window last saw the file change: refuse if it has since
    expect_mtime: Option<f64>,
}

#[derive(Serialize)]
struct Written {
    file: String,
    mtime: f64,
}

fn write(p: Write) -> Result<Written, String> {
    static COUNT: AtomicU64 = AtomicU64::new(0);

    let f = abs(&p.file)?;
    let before = fs::metadata(&f).ok(); // None: a new file
    if let (Some(expected), Some(m)) = (p.expect_mtime.filter(|t| *t != 0.0), &before)
        && (mtime(m) - expected).abs() > 1.0
    {
        return Err(format!("{} changed on disk since you opened it", name(&f)));
    }
    let dir = f.parent().unwrap_or(&f);
    fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;

    // Write a new file next to it, then swap: a crash never leaves half a file.
    // The number keeps two saves at the same moment apart.
    let tmp = dir.join(format!(".{}.cpw-{}-{}", name(&f), std::process::id(), COUNT.fetch_add(1, Relaxed)));
    let swap = || {
        fs::write(&tmp, &p.text).map_err(failed("open", &tmp))?;
        if let Some(m) = &before {
            // scripts stay executable
            fs::set_permissions(&tmp, m.permissions()).map_err(failed("chmod", &tmp))?;
        }
        fs::rename(&tmp, &f).map_err(failed("rename", &f))
    };
    swap().inspect_err(|_| drop(fs::remove_file(&tmp)))?;
    let after = fs::metadata(&f).map_err(failed("stat", &f))?;
    Ok(Written { file: text(&f), mtime: mtime(&after) })
}

// ---- create, rename, trash --------------------------------------------------

#[derive(Serialize)]
struct Made {
    path: String,
}

#[derive(Deserialize)]
struct Create {
    file: Option<String>,
    dir: Option<String>,
}

fn create(p: Create) -> Result<Made, String> {
    if let Some(dir) = p.dir.filter(|d| !d.is_empty()) {
        let d = abs(&dir)?;
        fs::create_dir_all(&d).map_err(failed("mkdir", &d))?;
        return Ok(Made { path: text(&d) });
    }
    let f = abs(&p.file.unwrap_or_default())?;
    let dir = f.parent().unwrap_or(&f);
    fs::create_dir_all(dir).map_err(failed("mkdir", dir))?;
    fs::File::create_new(&f).map_err(failed("open", &f))?; // fails if it's there already
    Ok(Made { path: text(&f) })
}

#[derive(Deserialize)]
struct FromTo {
    from: String,
    to: String,
}

fn rename(p: FromTo) -> Result<Made, String> {
    let (a, b) = (abs(&p.from)?, abs(&p.to)?);
    if b.exists() {
        return Err(format!("{} already exists", name(&b)));
    }
    fs::rename(&a, &b).map_err(|e| format!("{} -> '{}'", failed("rename", &a)(e), text(&b)))?;
    Ok(Made { path: text(&b) })
}

/// Never deletes: the trash (Windows: the Recycle Bin), so a slip can be undone
fn trash(p: OneFile) -> Result<serde_json::Value, String> {
    let f = abs(&p.file)?;
    let (mut cmd, bin) = if cfg!(windows) {
        let mut c = Command::new("powershell.exe");
        // the path goes in the environment, where no character in it is special
        c.args(["-NoProfile", "-NonInteractive", "-Command", RECYCLE]).env("CPW_TRASH", &f).env_remove("PSModulePath");
        (c, "the Recycle Bin")
    } else {
        let mut c = Command::new("gio");
        c.arg("trash").arg(&f);
        (c, "trash")
    };
    let out = quiet(&mut cmd).output().map_err(|e| format!("Couldn't move to {bin}: {}: {e}", cmd.get_program().display()))?;
    if !out.status.success() {
        return Err(format!("Couldn't move to {bin}: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(json!({ "ok": true }))
}

const RECYCLE: &str = "Add-Type -AssemblyName Microsoft.VisualBasic; $f = $env:CPW_TRASH; \
    if (Test-Path -LiteralPath $f -PathType Container) { [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($f, 'OnlyErrorDialogs', 'SendToRecycleBin') } \
    else { [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($f, 'OnlyErrorDialogs', 'SendToRecycleBin') }";

/// No input, and on Windows no console window flashing up
fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(cmd, 0x0800_0000);
    cmd.stdin(Stdio::null())
}

// ---- the quick-open index ---------------------------------------------------

const SKIP: &[&str] = &[".git", "node_modules", ".cache", "__pycache__", ".ccls-cache", ".clangd", "build", "_deps", "CMakeFiles"];

#[derive(Deserialize)]
struct Index {
    root: String,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct Indexed {
    root: String,
    files: Vec<String>,
    truncated: bool,
}

fn index(p: Index) -> Result<Indexed, String> {
    fn walk(root: &Path, dir: &Path, depth: u32, limit: usize, out: &mut Vec<String>) {
        if depth > 12 {
            return;
        }
        // a folder we may not read is just not in the index
        for e in entries(dir).unwrap_or_default() {
            if out.len() >= limit {
                return;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') && name != ".clangd" {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                if !SKIP.contains(&&*name) {
                    walk(root, &path, depth + 1, limit, out);
                }
            } else if kind.is_file() {
                out.push(text(path.strip_prefix(root).unwrap_or(&path)));
            }
        }
    }
    let root = abs(&p.root)?;
    let limit = p.limit.unwrap_or(30_000);
    let mut files = Vec::new();
    walk(&root, &root, 0, limit, &mut files);
    Ok(Indexed { root: text(&root), truncated: files.len() >= limit, files })
}

// ---- search -----------------------------------------------------------------

#[derive(Deserialize)]
struct Grep {
    root: String,
    query: String,
    limit: Option<usize>,
}

#[derive(Serialize, Debug, PartialEq)]
struct Hit {
    file: String,
    line: u64,
    col: u64,
    text: String,
}

/// ripgrep when it's there, grep otherwise
fn grep(p: Grep) -> Result<Vec<Hit>, String> {
    let root = abs(&p.root)?;
    let limit = p.limit.unwrap_or(400);
    let mut rg = Command::new("rg");
    rg.args(["--line-number", "--column", "--no-heading", "--color", "never", "--max-count", "50", "--fixed-strings", "--smart-case", "--"]);
    let mut grep = Command::new("grep");
    grep.args(["-rnIF", "--exclude-dir=.git", "--"]);

    for mut cmd in [rg, grep] {
        cmd.arg(&p.query).arg(&root).stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(mut child) = quiet(&mut cmd).spawn() else { continue };
        let mut hits = Vec::new();
        let mut lines = BufReader::new(child.stdout.take().expect("piped above"));
        let mut line = Vec::new();
        // read as it searches, and stop it as soon as there's enough
        while hits.len() < limit && lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            hits.extend(hit(String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r'])));
            line.clear();
        }
        let _ = child.kill();
        let _ = child.wait();
        return Ok(hits);
    }
    Ok(Vec::new())
}

/// file:line:column:text (ripgrep) or file:line:text (grep). A Windows path
/// has a colon of its own, so look for the first one followed by a number.
fn hit(s: &str) -> Option<Hit> {
    /// "12:rest" -> (12, "rest")
    fn number(s: &str) -> Option<(u64, &str)> {
        let (n, rest) = s.split_once(':')?;
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok().map(|n| (n, rest)))?
    }
    s.match_indices(':').find_map(|(i, _)| {
        let (line, rest) = number(&s[i + 1..])?;
        let (col, rest) = number(rest).unwrap_or((1, rest));
        Some(Hit { file: s[..i].to_string(), line, col, text: rest.chars().take(300).collect() })
    })
}

// ---- copy a vault's code out ------------------------------------------------

#[derive(Serialize)]
struct Copied {
    to: String,
    copied: u32,
    kept: u32,
    gitignore: bool,
}

/// Everything under `from`, never replacing a file that's already there (your
/// work wins), and without build output: (how many copied, how many kept)
pub fn copy_missing(from: &Path, to: &Path) -> Result<(u32, u32), String> {
    let (mut copied, mut kept) = (0, 0);
    fs::create_dir_all(to).map_err(failed("mkdir", to))?;
    for e in entries(from).map_err(failed("scandir", from))? {
        let name = e.file_name();
        if ["build", "target", ".git", "node_modules"].iter().any(|skip| name == *skip) {
            continue;
        }
        let (a, b): (PathBuf, PathBuf) = (e.path(), to.join(&name));
        let kind = e.file_type().map_err(failed("lstat", &a))?;
        if kind.is_dir() {
            let (c, k) = copy_missing(&a, &b)?;
            copied += c;
            kept += k;
        } else if kind.is_file() {
            if b.exists() {
                kept += 1;
            } else {
                fs::copy(&a, &b).map_err(failed("copyfile", &a))?; // permissions too
                copied += 1;
            }
        }
    }
    Ok((copied, kept))
}

fn copy_dir(p: FromTo) -> Result<Copied, String> {
    let (from, to) = (abs(&p.from)?, abs(&p.to)?);
    if !from.exists() {
        return Err(format!("{} doesn't exist", text(&from)));
    }
    if to.starts_with(&from) {
        return Err("Copy it somewhere outside the vault".into());
    }
    let (copied, kept) = copy_missing(&from, &to)?;
    let mut done = Copied { to: text(&to), copied, kept, gitignore: false };
    // CMake's build/ and clangd's index don't belong in git
    let ignore = to.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "# made by MHDE when it copied the vault's code\nbuild/\n.cache/\n").map_err(failed("open", &ignore))?;
        done.gitignore = true;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(file: &str, line: u64, col: u64, text: &str) -> Option<Hit> {
        Some(Hit { file: file.into(), line, col, text: text.into() })
    }

    #[test]
    fn search_results() {
        assert_eq!(hit("/a/b.c:12:5:int x;"), h("/a/b.c", 12, 5, "int x;"));
        assert_eq!(hit("/a/b.c:12:int x;"), h("/a/b.c", 12, 1, "int x;"));
        assert_eq!(hit("C:\\a\\b.c:3:1:x: y"), h("C:\\a\\b.c", 3, 1, "x: y"));
        assert_eq!(hit("/a/b.c:12:5:"), h("/a/b.c", 12, 5, ""));
        assert_eq!(hit("Binary file matches"), None);
        assert_eq!(hit(&format!("f:1:1:{}", "é".repeat(400))).unwrap().text.chars().count(), 300);
    }

    #[test]
    fn names_in_a_persons_order() {
        let mut v = ["b", "É", "a", "B", "_x", "A", "10", "9", "z", "e", "f"];
        v.sort_by(|a, b| by_name(a, b));
        assert_eq!(v, ["_x", "10", "9", "a", "A", "b", "B", "e", "É", "f", "z"]);
    }
}
