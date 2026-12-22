//! `import std;` (C++23) for lone files and the sandbox.
//!
//! It doesn't read a header: the standard library has to be built into a
//! "module" first, and compilers don't do that for you yet. So it's done here,
//! once per compiler and set of flags, and kept in the app's data folder.
//!
//! - clang++ with libc++: std.cppm becomes std.pcm, and std.o
//! - g++ 15 or newer: bits/std.cc becomes gcm.cache/std.gcm, and std.o

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::files::failed;
use crate::paths::{data_dir, text, tidy};
use crate::run::{Capture, Captured, Runs};
use crate::system::{self, install_line, which};

/// What to add to a compile
pub struct Module {
    pub cc: String,
    pub std: String,
    /// Before the source file
    pub args: Vec<String>,
    /// And after it
    pub inputs: Vec<String>,
    pub note: String,
}

/// Which modules a file imports, in the order to build them: std, and perhaps
/// std.compat. A header it includes with "quotes" may do it for the file.
pub fn imports(file: &Path) -> Option<Vec<&'static str>> {
    fn look(file: &Path, seen: &mut Vec<PathBuf>, depth: u32, found: &mut (bool, bool)) {
        static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s:/\*.*?\*/)|//[^\n]*").unwrap());
        static IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*(?:export\s+)?import\s+std(\.compat)?\s*;").unwrap());
        static INCLUDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*#\s*include\s*"([^"]+)""#).unwrap());
        if depth > 4 || seen.iter().any(|s| s == file) {
            return;
        }
        seen.push(file.into());
        let Ok(bytes) = fs::read(file) else { return };
        let code = String::from_utf8_lossy(&bytes);
        let code = COMMENT.replace_all(&code, "");
        for m in IMPORT.captures_iter(&code) {
            if m.get(1).is_some() { found.1 = true } else { found.0 = true }
        }
        for m in INCLUDE.captures_iter(&code) {
            look(&tidy(&file.with_file_name(&m[1])), seen, depth + 1, found);
        }
    }
    let mut found = (false, false);
    look(file, &mut vec![], 0, &mut found);
    match found {
        (false, false) => None,
        (_, false) => Some(vec!["std"]),
        (_, true) => Some(vec!["std", "std.compat"]),
    }
}

async fn run(runs: &Runs, cc: &str, args: Vec<String>, dir: &Path) -> Captured {
    runs.capture(Capture::new(cc, args, dir)).await
}

/// Build the modules, unless they're there already. The error says in plain
/// words why this compiler can't.
pub async fn prepare(runs: &Runs, cc: &str, std: &str, flags: &[String], wanted: &[&str]) -> Result<Module, String> {
    let here = Path::new(".");
    let new_enough = matches!(std, "c++23" | "c++2c" | "c++26");
    let std = if new_enough { std } else { "c++23" };
    let note = if new_enough { "" } else { "import std; needs C++23: built with -std=c++23 (Settings → C++ standard sets the default)" };
    // the flags that have to be the same for the module and the program
    let mut all = vec![format!("-std={std}")];
    all.extend(flags.iter().filter(|f| !(f.starts_with("-W") || f.starts_with("-pedantic") || *f == "-o")).cloned());
    let version = run(runs, cc, vec!["--version".into()], here).await.out;
    let version = version.lines().next().ok_or(format!("{cc} isn't installed"))?;
    let done = |args: Vec<String>, inputs: Vec<PathBuf>| Module { cc: cc.into(), std: std.into(), args, inputs: inputs.iter().map(|p| text(p)).collect(), note: note.into() };
    let failed_to = |name: &str, r: Captured| Err(format!("Building the {name} module failed:\n{}", r.err.chars().take(1500).collect::<String>()));

    if cc.contains("clang") {
        let sources = libcxx(runs, cc).await.filter(|m| m.iter().any(|m| m.name == "std")).ok_or_else(|| {
            let how = if system::windows() { "Run \"Install on Windows (no WSL).cmd\" again (llvm-mingw has them).".into() } else { format!("On Ubuntu: {}", install_line(&["libc++-18-dev", "libc++abi-18-dev"])) };
            format!("import std; needs libc++'s module files, and {cc} can't find them. {how}")
        })?;
        all.push("-stdlib=libc++".into());
        let dir = cache_dir(cc, version, &all)?;
        let (pcm, obj) = (|n: &str| dir.join(format!("{n}.pcm")), |n: &str| dir.join(format!("{n}.o")));
        for name in wanted.iter().filter(|n| !obj(n).exists()) {
            let m = sources.iter().find(|m| m.name == *name).ok_or(format!("libc++ has no {name} module here"))?;
            let on_std = if *name == "std" { vec![] } else { vec![format!("-fmodule-file=std={}", text(&pcm("std")))] };
            // Each step writes to another name first: half a file is never used
            let (out, tmp) = (pcm(name), pcm(name).with_extension("pcm.tmp"));
            let mut args = [all.clone(), on_std.clone(), m.includes.iter().flat_map(|i| ["-isystem".into(), text(i)]).collect()].concat();
            args.extend(["-w", "-Wno-reserved-module-identifier", "--precompile", "-o", &text(&tmp), &text(&m.source)].map(String::from));
            let r = run(runs, cc, args, &dir).await;
            if r.code != Some(0) {
                return failed_to(name, r);
            }
            fs::rename(&tmp, &out).map_err(failed("rename", &tmp))?;
            let tmp = obj(name).with_extension("o.tmp");
            let mut args = [all.clone(), on_std].concat();
            args.extend(["-w", "-Wno-unused-command-line-argument", "-c", &text(&out), "-o", &text(&tmp)].map(String::from));
            let r = run(runs, cc, args, &dir).await;
            if r.code != Some(0) {
                return failed_to(name, r);
            }
            fs::rename(&tmp, obj(name)).map_err(failed("rename", &tmp))?;
        }
        let mut args = vec!["-stdlib=libc++".to_string()];
        args.extend(wanted.iter().map(|n| format!("-fmodule-file={n}={}", text(&pcm(n)))));
        return Ok(done(args, wanted.iter().map(|n| obj(n)).collect()));
    }

    let version_number = run(runs, cc, vec!["-dumpversion".into()], here).await.out;
    let major: u32 = version_number.trim().split('.').next().and_then(|v| v.parse().ok()).unwrap_or(0);
    if major < 15 {
        return Err(format!(
            "import std; needs g++ 15 or newer, and this is g++ {major}. Choose clang++ in Settings → C++ compiler (with libc++), or use #include <iostream> and friends instead."
        ));
    }
    all.push("-fmodules".into());
    let dir = cache_dir(cc, version, &all)?;
    let obj = |n: &str| dir.join(format!("{n}.o"));
    for name in wanted.iter().filter(|n| !obj(n).exists()) {
        let mut args = all.clone();
        args.extend(["-w", "-fsearch-include-path", "-c", &format!("bits/{name}.cc"), "-o", &text(&obj(name))].map(String::from));
        let r = run(runs, cc, args, &dir).await;
        if r.code != Some(0) {
            return failed_to(name, r);
        }
    }
    // where g++ finds them
    let map = dir.join("modules.map");
    let lines: String = ["std", "std.compat"].iter().map(|n| format!("{n} {}\n", text(&dir.join("gcm.cache").join(format!("{n}.gcm"))))).collect();
    fs::write(&map, lines).map_err(failed("open", &map))?;
    Ok(done(vec!["-fmodules".into(), format!("-fmodule-mapper={}", text(&map))], wanted.iter().map(|n| obj(n)).collect()))
}

/// A folder for this compiler and these flags
fn cache_dir(cc: &str, version: &str, flags: &[String]) -> Result<PathBuf, String> {
    let cc = which(cc).map_or(cc.into(), |p| text(&p));
    let key = serde_json::json!([cc, version, flags]).to_string();
    let hash: String = Sha256::digest(key).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let dir = data_dir().join("std-module").join(hash);
    fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
    Ok(dir)
}

struct Source {
    name: String,
    source: PathBuf,
    includes: Vec<PathBuf>,
}

/// Where libc++'s module sources are, from its libc++.modules.json
async fn libcxx(runs: &Runs, cc: &str) -> Option<Vec<Source>> {
    let args = ["-stdlib=libc++", "-print-file-name=libc++.modules.json"].map(String::from).to_vec();
    let said = run(runs, cc, args, Path::new(".")).await.out;
    let said = PathBuf::from(said.trim());
    let json = if said.is_absolute() && said.exists() {
        said
    } else {
        // llvm-mingw keeps it in <target>/lib, next to its own bin
        let root = which(cc)?.canonicalize().ok()?.parent()?.parent()?.to_path_buf();
        [root.join("x86_64-w64-mingw32"), root].iter().map(|d| d.join("lib").join("libc++.modules.json")).find(|p| p.exists())?
    };
    let base = json.parent()?;
    let known: Value = serde_json::from_str(&fs::read_to_string(&json).ok()?).ok()?;
    let one = |m: &Value| {
        let includes = m["local-arguments"]["system-include-directories"].as_array().into_iter().flatten().filter_map(|d| Some(tidy(&base.join(d.as_str()?)))).collect();
        Some(Source { name: m["logical-name"].as_str()?.into(), source: tidy(&base.join(m["source-path"].as_str()?)), includes })
    };
    Some(known["modules"].as_array()?.iter().filter_map(one).collect())
}
