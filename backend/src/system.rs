//! Which system this is, and what follows from it: where programs are, how to
//! install the missing ones, whether this is WSL. The same rules as
//! server/platform.js and server/distro.js.
//!
//! `WORKBENCH_PLATFORM=openbsd` (or `win32`) pretends, and so do
//! `WORKBENCH_DISTRO` and `WORKBENCH_WSL`: for the tests.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{Value, json};

use crate::paths::{home, text};

/// As Node names it, which is what the window knows
pub static NAME: LazyLock<String> = LazyLock::new(|| {
    set("WORKBENCH_PLATFORM").unwrap_or_else(|| match env::consts::OS {
        "windows" => "win32".into(),
        "macos" => "darwin".into(),
        os => os.into(),
    })
});

pub fn windows() -> bool {
    *NAME == "win32"
}
pub fn openbsd() -> bool {
    *NAME == "openbsd"
}

/// An environment variable that has something in it
fn set(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

/// Where a program is, on PATH. On Windows "clang" finds clang.exe.
pub fn which(cmd: &str) -> Option<PathBuf> {
    let endings = if cfg!(windows) && Path::new(cmd).extension().is_none() {
        env::var("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD".into()).split(';').map(str::to_lowercase).collect()
    } else {
        vec![String::new()]
    };
    let path = env::var_os("PATH")?;
    env::split_paths(&path).filter(|d| !d.as_os_str().is_empty()).flat_map(|d| endings.iter().map(move |e| d.join(format!("{cmd}{e}"))).collect::<Vec<_>>()).find(|p| runs(p))
}

fn runs(p: &Path) -> bool {
    #[cfg(unix)]
    if rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_err() {
        return false;
    }
    p.is_file()
}

/// (for C++, for C)
pub fn default_compilers() -> (&'static str, &'static str) {
    if NAME.ends_with("bsd") || windows() { ("clang++", "clang") } else { ("g++", "gcc") }
}

/// gdb, or OpenBSD's packaged one
pub fn gdb() -> String {
    if which("gdb").is_none() && which("egdb").is_some() { "egdb".into() } else { "gdb".into() }
}

/// A shell to run a command in: yours, or bash, or sh. On Windows w64devkit's
/// sh, so that the same little scripts work there.
pub fn shell() -> String {
    if windows() {
        return which("sh").map_or_else(|| set("COMSPEC").unwrap_or("cmd.exe".into()), |p| text(&p));
    }
    set("SHELL").unwrap_or_else(|| if Path::new("/bin/bash").exists() { "/bin/bash" } else { "/bin/sh" }.into())
}

/// What a new terminal runs
pub fn terminal_shell() -> Vec<String> {
    match which("sh") {
        // not -l: as a login shell w64devkit's goes to your home folder,
        // wherever it was opened
        Some(sh) if windows() => vec![text(&sh), if text(&sh).to_lowercase().contains("w64devkit") { "-i" } else { "-l" }.into()],
        None if windows() => vec!["powershell.exe".into(), "-NoLogo".into()],
        _ => vec![shell(), "-l".into()],
    }
}

// ---- which distribution -----------------------------------------------------

/// /etc/os-release: NAME="Ubuntu" and so on
static RELEASE: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let file = set("WORKBENCH_OS_RELEASE").unwrap_or("/etc/os-release".into());
    let text = fs::read_to_string(file).unwrap_or_default();
    let unquoted = |v: &str| v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v).to_string();
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), unquoted(v))).collect()
});

/// debian, fedora, openbsd, windows or other
pub static FAMILY: LazyLock<String> = LazyLock::new(|| {
    if let Some(d) = set("WORKBENCH_DISTRO") {
        return d;
    }
    let ids = ["ID", "ID_LIKE"].map(|k| RELEASE.get(k).map_or("", String::as_str)).join(" ").to_lowercase();
    let is = |names: &[&str]| ids.split(|c: char| !c.is_alphanumeric()).any(|id| names.contains(&id));
    match () {
        () if openbsd() => "openbsd",
        () if windows() => "windows",
        () if is(&["debian", "ubuntu"]) => "debian",
        () if is(&["fedora", "rhel", "centos"]) => "fedora",
        () => "other",
    }
    .into()
});

/// Linux inside Windows
pub static WSL: LazyLock<bool> = LazyLock::new(|| match set("WORKBENCH_WSL") {
    Some(v) => v == "1",
    None => {
        set("WSL_DISTRO_NAME").or_else(|| set("WSL_INTEROP")).is_some()
            || fs::read_to_string("/proc/sys/kernel/osrelease").is_ok_and(|r| r.to_lowercase().contains("microsoft"))
    }
});

pub fn info() -> Value {
    let get = |k: &str| RELEASE.get(k).filter(|v| !v.is_empty()).cloned();
    let (kind, version) = kernel();
    json!({
        "family": *FAMILY, "wsl": *WSL,
        "name": get("PRETTY_NAME").or_else(|| get("NAME")).unwrap_or_else(|| format!("{kind} {version}").trim().to_string()),
        "id": get("ID").unwrap_or_else(|| kind.to_lowercase()),
        "version": get("VERSION_ID").unwrap_or(version),
    })
}

#[cfg(unix)]
fn kernel() -> (String, String) {
    let u = rustix::system::uname();
    (u.sysname().to_string_lossy().into_owned(), u.release().to_string_lossy().into_owned())
}
#[cfg(not(unix))]
fn kernel() -> (String, String) {
    ("Windows".into(), String::new())
}

// ---- how to install something -----------------------------------------------

/// The package a tool comes in: (tool, Fedora, Debian and Ubuntu)
const PACKAGES: &[(&str, &str, &str)] = &[
    ("g++", "gcc-c++", "g++"),
    ("ctest", "cmake", "cmake"),
    ("clang++", "clang", "clang"),
    ("ninja", "ninja-build", "ninja-build"),
    ("clangd", "clang-tools-extra", "clangd"),
    ("clang-tidy", "clang-tools-extra", "clang-tidy"),
    ("clang-format", "clang-tools-extra", "clang-format"),
    ("rg", "ripgrep", "ripgrep"),
    ("c++filt", "binutils", "binutils"),
    ("secret-tool", "libsecret", "libsecret-tools"),
    ("gio", "glib2", "libglib2.0-bin"),
    ("man", "man-db man-pages", "man-db manpages-dev"),
    ("wslview", "wslu", "wslu"),
    ("libclang-rt", "compiler-rt", "libclang-rt-dev"),
];
/// OpenBSD: "" is part of the system itself
const OPENBSD_PACKAGES: &[(&str, &str)] = &[
    ("make", ""),
    ("clang++", ""),
    ("clang", ""),
    ("man", ""),
    ("wslview", ""),
    ("libclang-rt", ""),
    ("ctest", "cmake"),
    ("egdb", "gdb"),
    ("clangd", "clang-tools-extra"),
    ("clang-tidy", "clang-tools-extra"),
    ("clang-format", "clang-tools-extra"),
    ("rg", "ripgrep"),
    ("c++filt", "binutils"),
    ("secret-tool", "libsecret"),
    ("gio", "glib2"),
    ("python3", "python%3"),
    ("dosbox-x", "dosbox"),
    ("chrome", "chromium"),
];
/// (tool, rustup's name for it, OpenBSD's package)
const RUST_TOOLS: &[(&str, &str, &str)] = &[
    ("rustc", "", "rust"),
    ("cargo", "", "rust"),
    ("rust-gdb", "", "rust"),
    ("rust-analyzer", "rust-analyzer", "rust-analyzer"),
    ("clippy-driver", "clippy", "rust-clippy"),
    ("rustfmt", "rustfmt", "rust-rustfmt"),
];

/// None: nothing to install, it's part of the system
pub fn package(tool: &str) -> Option<&str> {
    if *FAMILY == "openbsd" {
        return OPENBSD_PACKAGES.iter().find(|p| p.0 == tool).map_or(Some(tool), |p| Some(p.1).filter(|p| !p.is_empty()));
    }
    Some(PACKAGES.iter().find(|p| p.0 == tool).map_or(tool, |p| if *FAMILY == "fedora" { p.1 } else { p.2 }))
}

/// The command that installs these packages here
pub fn install_line(packages: &[&str]) -> String {
    let mut list: Vec<&str> = vec![];
    for p in packages.iter().flat_map(|p| p.split_whitespace()) {
        if !list.contains(&p) {
            list.push(p);
        }
    }
    let list = list.join(" ");
    match FAMILY.as_str() {
        "openbsd" => format!("doas pkg_add {list}"),
        "debian" => format!("sudo apt install {list}"),
        "fedora" => format!("sudo dnf install {list}"),
        _ => format!("install {list} with your package manager"),
    }
}

/// "sudo apt install clangd", for an error message
pub fn install_hint(tool: &str) -> String {
    let family = FAMILY.as_str();
    if let Some((_, component, openbsd)) = RUST_TOOLS.iter().find(|t| t.0 == tool) {
        return match family {
            "openbsd" => format!("doas pkg_add {openbsd}"),
            "windows" => "run \"Install on Windows (no WSL).cmd\" again: it installs Rust with rustup".into(),
            _ if !component.is_empty() && which("rustup").is_some() => format!("rustup component add {component}"),
            _ => "install Rust with rustup: bash scripts/setup-ubuntu.sh --with-rust (or see rustup.rs)".into(),
        };
    }
    match (family, tool) {
        ("windows", "valgrind") => "Valgrind doesn't exist for Windows: the sanitizers find the same bugs (or use the WSL version)".into(),
        ("windows", "dosbox-x" | "owcc" | "wslview" | "secret-tool" | "gio" | "man") => "not part of the Windows version".into(),
        ("windows", _) => r#"run "Install on Windows (no WSL).cmd" again: it sets up the toolchain in %LOCALAPPDATA%\CppPathWorkbenchNative\tools"#.into(),
        ("openbsd", "g++" | "gcc") => "OpenBSD's compiler is clang: choose clang++ / clang in Settings → Build (or doas pkg_add g++, which installs as eg++)".into(),
        ("openbsd", "gdb" | "egdb") => "doas pkg_add gdb (it installs as egdb, which the app uses)".into(),
        ("openbsd", "libclang-rt") => "OpenBSD has no libFuzzer: fuzz on Linux or WSL".into(),
        ("openbsd", "wslview") => "not needed on OpenBSD".into(),
        ("fedora", "dosbox-x") => "sudo dnf copr enable rob72/DOSBox-X && sudo dnf install dosbox-x".into(),
        _ => package(tool).map_or("part of OpenBSD itself".into(), |p| install_line(&[p])),
    }
}

// ---- looking for a vault ----------------------------------------------------

/// Windows' user folders, seen from WSL (/mnt/c/Users/you)
fn windows_homes() -> Vec<PathBuf> {
    const NOT_PEOPLE: &[&str] = &["public", "default", "default user", "all users", "defaultuser0", "wdagutilityaccount"];
    let pretend = set("WORKBENCH_WIN_USERS");
    if !*WSL && pretend.is_none() {
        return vec![];
    }
    folders(Path::new(&pretend.unwrap_or("/mnt/c/Users".into()))).into_iter().filter(|(name, _)| !NOT_PEOPLE.contains(&name.to_lowercase().as_str())).map(|(_, p)| p).collect()
}

/// The folders in a folder, by name (links don't count)
fn folders(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(all) = fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<_> = all.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    v.sort();
    v
}

/// Your home folder, and under WSL your Windows Documents, OneDrive and
/// Desktop too: (folder, how deep)
fn places() -> Vec<(PathBuf, u32)> {
    let mut all = vec![(home(), 3)];
    all.extend(["Documents", "Obsidian", "Notes", "vault", "CPP"].map(|d| (home().join(d), 4)));
    for w in windows_homes() {
        all.extend([("Documents", 4), ("Desktop", 3), ("Obsidian", 4)].map(|(d, deep)| (w.join(d), deep)));
        for (name, p) in folders(&w) {
            if name.to_lowercase().starts_with("onedrive") {
                all.extend([(p.join("Documents"), 4), (p, 3)]);
            }
        }
        all.push((w, 2));
    }
    all
}

/// The first folder with `marker` in it, outside `not_in`. It looks at a few
/// thousand folders at most.
pub fn find_folder_with(marker: &str, not_in: &Path) -> Option<PathBuf> {
    const SKIP: &[&str] = &[
        "node_modules", "build", "snap", "appdata", "application data", "local settings", "program files", "program files (x86)",
        "windows", "$recycle.bin", "anaconda3", "miniconda3", "go",
    ];
    struct Walk<'a> {
        marker: &'a str,
        not_in: &'a Path,
        left: u32,
        /// How deep we've looked below each folder
        seen: HashMap<PathBuf, u32>,
    }
    impl Walk<'_> {
        fn look(&mut self, dir: &Path, depth: u32) -> Option<PathBuf> {
            if self.left == 0 || self.seen.get(dir).is_some_and(|d| *d >= depth) {
                return None;
            }
            self.left -= 1;
            self.seen.insert(dir.to_path_buf(), depth);
            if dir.join(self.marker).exists() && !dir.starts_with(self.not_in) {
                return Some(dir.to_path_buf());
            }
            if depth == 0 {
                return None;
            }
            let inside = folders(dir).into_iter().filter(|(name, _)| !name.starts_with('.') && !SKIP.contains(&name.to_lowercase().as_str()));
            inside.into_iter().find_map(|(_, p)| self.look(&p, depth - 1))
        }
    }
    let mut walk = Walk { marker, not_in, left: 4000, seen: HashMap::new() };
    places().into_iter().find_map(|(dir, depth)| walk.look(&dir, depth))
}

// ---- Windows' own toolchain -------------------------------------------------

/// Windows: where the installer puts the compilers, and "Install it" your
/// own programs
pub fn tools_dir() -> PathBuf {
    let var = |k| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let local = || var("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData").join("Local"));
    var("CPW_TOOLS").unwrap_or_else(|| local().join("CppPathWorkbenchNative").join("tools"))
}

/// Everything this program starts finds its tools through this PATH
pub fn setup_path() {
    setup_windows_path();
    // rustup's programs, which a desktop launcher's PATH usually lacks
    let cargo = env::var_os("CARGO_HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join("bin"));
    let old = env::var_os("PATH").unwrap_or_default();
    let known: Vec<PathBuf> = env::split_paths(&old).collect();
    let more = cargo.into_iter().chain([home().join(".cargo").join("bin")]).filter(|d| d.is_dir() && !known.contains(d));
    if let Ok(new) = env::join_paths(more.chain(known.iter().cloned())) {
        // SAFETY: called at the start of main, before another thread could be
        // reading the environment
        unsafe { env::set_var("PATH", new) };
    }
}

/// Windows: the installer's compilers and tools go first on PATH, before any
/// others you have
fn setup_windows_path() {
    if !cfg!(windows) {
        return;
    }
    let var = |k| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let tools = tools_dir();
    // llvm-mingw first, so clang's own tools win; its x86_64-w64-mingw32\bin
    // has the AddressSanitizer DLL that programs load
    let ours = [r"llvm-mingw\bin", r"llvm-mingw\x86_64-w64-mingw32\bin", r"w64devkit\bin", r"cmake\bin", "ninja", r"mingit\cmd", r"mingit\usr\bin", "node", r"cargo\bin", "mybin"];
    let ours: Vec<PathBuf> = ours.iter().map(|d| tools.join(d)).filter(|d| d.is_dir()).collect();
    // the installer puts them at the end of your PATH: not twice
    let same = |d: &Path| text(d).trim_end_matches(['\\', '/']).to_lowercase();
    let known: Vec<String> = ours.iter().map(|d| same(d)).collect();
    let old = env::var_os("PATH").unwrap_or_default();
    let others = env::split_paths(&old).filter(|d| !d.as_os_str().is_empty() && !known.contains(&same(d)));
    // SAFETY: as in setup_path
    unsafe {
        if let Ok(new) = env::join_paths(ours.iter().cloned().chain(others)) {
            env::set_var("PATH", new);
        }
        // rustup's rustc.exe and cargo.exe find the real ones through these two
        for (name, dir) in [("RUSTUP_HOME", tools.join("rustup")), ("CARGO_HOME", tools.join("cargo"))] {
            if var(name).is_none() && dir.is_dir() {
                env::set_var(name, dir);
            }
        }
    }
}

/// Start a program without a console window flashing up
#[cfg(windows)]
pub const NO_CONSOLE: u32 = 0x0800_0000;

/// Windows' own PowerShell, for a script of ours. If MHDE was started from the
/// newer PowerShell 7, that one's PSModulePath comes along, and half of this
/// one's commands (Get-FileHash, ConvertTo-SecureString...) don't load.
pub fn powershell() -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"]).env_remove("PSModulePath");
    #[cfg(windows)]
    cmd.creation_flags(NO_CONSOLE);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_programs() {
        assert!(which(if cfg!(windows) { "cmd" } else { "sh" }).is_some());
        assert_eq!(which("no-such-program"), None);
    }
}
