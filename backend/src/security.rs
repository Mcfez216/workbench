//! The security lab, all on your own programs: which protections one was built
//! with (and the same source built three ways, to compare), fuzzing with
//! libFuzzer, what's inside a binary, clang-tidy's secure-coding checks, and
//! manual pages.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;
use serde_json::{Value, json};

use crate::build::single::{Compile, sanitizer_flags};
use crate::build::{Builder, exe, q, write};
use crate::files::failed;
use crate::paths::{data_dir, expand, name, text};
use crate::project::declaration;
use crate::roots;
use crate::rpc::{Answer, answer};
use crate::run::{Capture, Captured, Stream};
use crate::system;

macro_rules! regex {
    ($r:expr) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap());
        &*R
    }};
}

pub async fn call(method: &str, params: &str, builder: &Builder) -> Answer {
    let p: Value = serde_json::from_str(params).map_err(|e| format!("{method}: {e}"))?;
    let given = |key: &str| p[key].as_str().unwrap_or_default();
    let lab = Lab { builder };
    answer(match method {
        "security.checksec" => {
            let file = elf(given("exe"))?;
            lab.protections(&file).await?
        }
        "security.compare" => lab.compare(given("source"), p["lang"] != "cpp").await?,
        "security.fuzz" => lab.fuzz(&p).await?,
        "security.crashes" => crashes(&p)?,
        "security.fuzzTemplate" => fuzz_template(&expand(given("file")), given("func"), given("signature"))?,
        "security.inspect" => lab.inspect(&elf(given("exe"))?, p["what"].as_str().unwrap_or("overview"), p["symbol"].as_str().filter(|s| !s.is_empty())).await?,
        "security.binaries" => lab.binaries(given("file")),
        "security.cert" => return builder.call("analyze.tidy", &json!({ "file": given("file"), "checks": CERT }).to_string()).await,
        "man.page" => lab.man(given("page")).await?,
        _ => return Err(format!("Unknown method {method}")),
    })
}

const CERT: &str = "cert-*,clang-analyzer-security.*,bugprone-*,-bugprone-easily-swappable-parameters,clang-analyzer-unix.*,clang-analyzer-core.*";

fn is_elf(file: &Path) -> bool {
    use std::io::Read;
    let mut start = [0; 4];
    fs::File::open(file).and_then(|mut f| f.read_exact(&mut start)).is_ok() && start == *b"\x7fELF"
}

/// A Linux program, or why not
fn elf(given: &str) -> Result<PathBuf, String> {
    let file = expand(given);
    if !file.is_file() {
        return Err(format!("{} isn't built yet", name(&file)));
    }
    match is_elf(&file) {
        true => Ok(file),
        false if system::windows() => Err("The binary inspector reads Linux programs (ELF), and Windows makes .exe (PE) ones: this part of the security lab needs Linux or WSL".into()),
        false => Err(format!("{} isn't a Linux program (ELF)", name(&file))),
    }
}

/// Each protection: what it stops, and the flag that turns it on
const PROTECTIONS: [(&str, &str, &str, &str); 7] = [
    ("pie", "PIE (position independent)", "The program loads at a random address each run (ASLR), so an attacker can't know where its code is.", "-fPIE -pie (most distributions do this by default)"),
    ("nx", "NX (non-executable stack)", "Data on the stack can't be run as code, so injected bytes in a buffer won't execute.", "-Wl,-z,noexecstack (the default; -z execstack turns it off)"),
    ("canary", "Stack canary", "A secret value next to the return address; a stack overflow changes it and the program stops before returning.", "-fstack-protector-strong"),
    ("relro", "RELRO", "Makes the tables of library function addresses (the GOT) read-only after start-up, so they can't be overwritten to hijack calls. \"Full\" does it for all of them.", "-Wl,-z,relro,-z,now (full)"),
    ("fortify", "FORTIFY_SOURCE", "memcpy, strcpy, sprintf... get checked versions that stop a copy too big for a buffer the compiler can see the size of.", "-D_FORTIFY_SOURCE=3 with optimisation (-O1 or more)"),
    ("sanitizers", "Sanitizers", "AddressSanitizer / UBSan built in: for finding bugs while you develop, not for shipping (they make a program bigger and slower).", "-fsanitize=address,undefined (Debug builds)"),
    ("symbols", "Debug symbols / not stripped", "Names and line numbers are in the binary: great for gdb, and for anyone reverse-engineering it.", "-g adds them; strip removes them"),
];

/// The same source three ways: what each flag changes
const VARIANTS: [(&str, &str, &[&str]); 3] = [
    ("off", "Everything off", &["-O0", "-fno-stack-protector", "-no-pie", "-fno-pie", "-U_FORTIFY_SOURCE", "-D_FORTIFY_SOURCE=0", "-z", "execstack", "-Wl,-z,norelro"]),
    ("default", "Your compiler's defaults", &["-O2"]),
    ("hardened", "Hardened", &["-O2", "-U_FORTIFY_SOURCE", "-D_FORTIFY_SOURCE=3", "-fstack-protector-strong", "-fstack-clash-protection", "-fcf-protection", "-fPIE", "-pie", "-Wl,-z,relro,-z,now", "-Wl,-z,noexecstack"]),
];

fn hardening_dir() -> PathBuf {
    data_dir().join("hardening")
}

struct Lab<'a> {
    builder: &'a Builder,
}

impl Lab<'_> {
    /// What a tool says about a file, in English
    async fn ask(&self, cmd: &str, args: &[&str], file: &Path) -> Captured {
        let args = args.iter().map(|a| a.to_string()).chain([text(file)]).collect();
        self.builder.runs.capture(Capture::new(cmd, args, &data_dir()).env("LC_ALL", "C").limit(60_000.0).keep(32 << 20)).await
    }

    async fn protections(&self, file: &Path) -> Result<Value, String> {
        let wide = |view: &'static str| async move { self.ask("readelf", &["-W", view], file).await };
        let (header, segments, dynamic, symbols, sections) = tokio::join!(wide("-h"), wide("-l"), wide("-d"), wide("-s"), wide("-S"));
        installed("readelf", &header)?;
        let kind = regex!(r"Type:\s+(\w+)").captures(&header.out).map_or("?".to_string(), |m| m[1].to_string());
        let stack = regex!(r"GNU_STACK\s+(?:\S+\s+){5}(\S+)").captures(&segments.out).is_some_and(|m| m[1].contains('E'));
        let relro = segments.out.contains("GNU_RELRO");
        let now = regex!(r"\(FLAGS\).*BIND_NOW|\(FLAGS_1\).*NOW|\(BIND_NOW\)").is_match(&dynamic.out);
        let mut checked: Vec<&str> = vec![];
        for m in regex!(r"\b__\w+_chk\b").find_iter(&symbols.out) {
            if !checked.contains(&m.as_str()) {
                checked.push(m.as_str());
            }
        }
        let has = |s: &str| symbols.out.contains(s);
        let names = [".debug_info", ".symtab"].iter().any(|s| sections.out.contains(s));
        let yes_no = |yes: bool| if yes { "on" } else { "off" }.to_string();
        let found: [(bool, String); 7] = [
            (kind == "DYN" && (regex!(r"\(FLAGS_1\).*PIE").is_match(&dynamic.out) || segments.out.contains("INTERP")), yes_no(kind == "DYN")),
            (!stack, if stack { "off (stack is executable)".into() } else { "on".into() }),
            (has("__stack_chk_fail"), yes_no(has("__stack_chk_fail"))),
            (relro && now, if !relro { "off" } else if now { "full" } else { "partial" }.into()),
            (!checked.is_empty(), match checked.len() {
                0 => "off (or nothing to check)".into(),
                n => format!("on ({}{})", checked[..n.min(4)].join(", "), if n > 4 { "..." } else { "" }),
            }),
            (has("__asan_init") || has("__ubsan_handle"), match (has("__asan_init"), has("__ubsan_handle")) {
                (true, true) => "ASan + UBSan",
                (true, false) => "ASan",
                (false, true) => "UBSan",
                _ => "none",
            }.into()),
            (names, if names { "present" } else { "stripped" }.into()),
        ];
        let items: Vec<_> = PROTECTIONS.iter().zip(found).map(|((id, name, what, how), (on, state))| json!({ "id": id, "name": name, "what": what, "how": how, "on": on, "state": state })).collect();
        Ok(json!({ "exe": file, "type": kind, "items": items }))
    }

    async fn compare(&self, source: &str, c: bool) -> Result<Value, String> {
        let b = self.builder;
        let (tc, dir) = (b.toolchain(c, None, None), hardening_dir());
        fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
        let src = dir.join(if c { "prog.c" } else { "prog.cpp" });
        write(&src, source)?;
        let mut variants = vec![];
        for (id, label, flags) in VARIANTS {
            let out = exe(dir.join(format!("prog-{id}")));
            let _ = fs::remove_file(&out);
            let args = [vec![format!("-std={}", tc.std)], flags.iter().map(|f| f.to_string()).collect(), vec!["-o".into(), text(&out), text(&src)]].concat();
            let r = b.tool(Stream::new(&tc.cc, args, &dir).title(format!("hardening: {label}")).quiet()).await;
            let mut v = json!({ "id": id, "label": label, "flags": flags, "ok": r.code == 0 });
            if r.code == 0 {
                v["exe"] = json!(out);
                v["size"] = fs::metadata(&out).map_err(failed("stat", &out))?.len().into();
                v["checks"] = self.protections(&elf(&text(&out))?).await?["items"].take();
            } else {
                v["error"] = r.output.unwrap_or_default().chars().take(1500).collect::<String>().into();
            }
            variants.push(v);
        }
        Ok(json!({ "compiler": tc.cc, "variants": variants }))
    }

    /// A fuzz target is a function that libFuzzer calls with made-up inputs.
    /// It's built with clang and the sanitizers, together with the other
    /// files next to it (those without a main of their own).
    async fn fuzz(&self, p: &Value) -> Result<Value, String> {
        let is_target = |text: &str| regex!(r"\bLLVMFuzzerTestOneInput\s*\(").is_match(text);
        let (target, mut files) = match p["source"].as_str() {
            Some(source) => {
                let target = sandbox().join(if p["lang"] == "cpp" { "fuzz.cpp" } else { "fuzz.c" });
                fs::create_dir_all(sandbox()).map_err(failed("mkdir", &sandbox()))?;
                write(&target, source)?;
                (target, vec![])
            }
            None => {
                let target = expand(p["file"].as_str().unwrap_or_default());
                let source = fs::read_to_string(&target).map_err(failed("open", &target))?;
                if !is_target(&source) {
                    return Err(format!("{} has no LLVMFuzzerTestOneInput: Security → New fuzz target makes one", name(&target)));
                }
                let same_kind = |f: &Path| f.extension().is_some_and(|e| if is_c(&target) { e == "c" } else { e == "cpp" || e == "cc" || e == "cxx" });
                let helps = |f: &PathBuf| {
                    let source = fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                    f != &target && same_kind(f) && !regex!(r"\bint\s+main\s*\(").is_match(&source) && !is_target(&source)
                };
                let mut others: Vec<PathBuf> = fs::read_dir(target.parent().unwrap_or(&target)).into_iter().flatten().flatten().map(|e| e.path()).filter(helps).collect();
                others.sort();
                (target, others)
            }
        };
        let b = self.builder;
        let c = is_c(&target);
        let cc = if c { "clang" } else { "clang++" };
        if system::which(cc).is_none() {
            return Err(format!("Fuzzing needs clang ({})", system::install_hint("clang")));
        }
        // says why, where there's no fuzzing
        let flags = ["-g", "-O1", "-fsanitize=fuzzer,address,undefined", "-fno-sanitize-recover=all"].map(String::from).to_vec();
        sanitizer_flags(flags.clone(), cc)?;
        let place = Fuzzing::of(&target);
        for d in [&place.crashes, &place.corpus] {
            fs::create_dir_all(d).map_err(failed("mkdir", d))?;
        }
        files.insert(0, target.clone());
        let mut tc = b.toolchain(c, None, None);
        tc.cc = cc.into();
        let flags = [flags, vec!["-I".into(), text(&place.dir)]].concat();
        let title = format!("fuzz: build {}", name(&target));
        let built = b.compile(Compile { files: &files, dir: &place.dir, tc, flags, more: &[], out: place.exe.clone(), title, quiet: false }).await?;
        let mut answer = built.answer;
        if !built.ok {
            if regex!(r"libclang_rt\.(fuzzer|asan)").is_match(&built.output) {
                return Err(format!("clang's fuzzing library is missing: {}", system::install_hint("libclang-rt")));
            }
            answer["ok"] = false.into();
            return Ok(answer);
        }
        let seconds = p["seconds"].as_f64().or_else(|| p["seconds"].as_str()?.trim().parse().ok()).filter(|s| *s != 0.0).unwrap_or(30.0).clamp(5.0, 600.0) as u32;
        let plain = |p: &Path| text(p).replace('"', "");
        let command = format!(
            "{} -max_total_time={seconds} -use_value_profile=1 -print_final_stats=1 -artifact_prefix={} {}; echo; echo \"Crashing inputs are kept in {}. Run one again: {} <file>\"",
            q(&place.exe), q(format!("{}/", text(&place.crashes))), q(&place.corpus), plain(&place.crashes), plain(&place.exe)
        );
        let terminal = b.run_program(&place.dir, &command, format!("fuzz: {}", place.name), Default::default(), &[]).await?;
        for (k, v) in [("ok", json!(true)), ("terminal", json!(terminal)), ("exe", json!(place.exe)), ("crashes", json!(place.crashes)), ("corpus", json!(place.corpus)), ("target", json!(target)), ("seconds", json!(seconds))] {
            answer[k] = v;
        }
        Ok(answer)
    }

    // ---- inside a binary -------------------------------------------------

    async fn inspect(&self, file: &Path, what: &str, symbol: Option<&str>) -> Result<Value, String> {
        match what {
            "overview" => {
                let header = self.ask("readelf", &["-W", "-h"], file).await;
                installed("readelf", &header)?;
                let of = |key: &str| header.out.lines().find_map(|l| l.trim_start().strip_prefix(key)?.strip_prefix(':')).unwrap_or_default().trim().to_string();
                let dynamic = self.ask("readelf", &["-W", "-d"], file).await.out;
                let libs: Vec<_> = regex!(r"Shared library: \[([^\]]+)\]").captures_iter(&dynamic).map(|m| m[1].to_string()).collect();
                let size = fs::metadata(file).map_err(failed("stat", file))?.len();
                Ok(json!({ "exe": file, "size": size, "class": of("Class"), "machine": of("Machine"), "type": of("Type"), "entry": of("Entry point address"), "libs": libs, "checksec": self.protections(file).await?["items"] }))
            }
            "sections" => {
                let r = self.ask("readelf", &["-W", "-S"], file).await;
                installed("readelf", &r)?;
                let row = regex!(r"(?m)^\s*\[\s*[0-9]+\]\s+(\S+)\s+(\S+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)[ \t]+\S+[ \t]+([A-Z]*)");
                let rows: Vec<_> = row.captures_iter(&r.out).filter(|m| &m[1] != "NULL").map(|m| json!({ "name": m[1], "type": m[2], "addr": m[3], "size": u64::from_str_radix(&m[5], 16).unwrap_or(0), "flags": m[6] })).collect();
                Ok(json!({ "rows": rows }))
            }
            "symbols" => self.symbols(file).await,
            "strings" => {
                let r = self.ask("strings", &["-a", "-n", "5", "-t", "x"], file).await;
                installed("strings", &r)?;
                let row = |l: &str| match l.trim_start().split_once(' ') {
                    Some((at, s)) if at.chars().all(|c| c.is_ascii_hexdigit()) => json!({ "offset": at, "text": s }),
                    _ => json!({ "offset": "", "text": l }),
                };
                Ok(json!({ "rows": r.out.lines().filter(|l| !l.is_empty()).take(3000).map(row).collect::<Vec<_>>() }))
            }
            "disasm" => {
                let only = symbol.map(|s| format!("--disassemble={s}"));
                let args: Vec<&str> = ["-d", "-M", "intel", "-C", "--no-show-raw-insn", "-w"].into_iter().chain(only.as_deref()).collect();
                let r = self.ask("objdump", &args, file).await;
                installed("objdump", &r)?;
                let heading = |l: &&str| !l.starts_with("Disassembly of section") && !regex!(r"^\S+:\s+file format").is_match(l);
                let code = r.out.lines().filter(heading).collect::<Vec<_>>().join("\n");
                let code: String = regex!(r"\n{3,}").replace_all(&code, "\n\n").trim().chars().take(400_000).collect();
                let said = if !code.is_empty() { code } else if !r.err.is_empty() { r.err } else { format!("No code for {}", symbol.unwrap_or("this")) };
                Ok(json!({ "text": said, "symbol": symbol }))
            }
            _ => Err(format!("Unknown view {what}")),
        }
    }

    async fn symbols(&self, file: &Path) -> Result<Value, String> {
        let r = self.ask("nm", &["-n", "--defined-only"], file).await;
        installed("nm", &r)?;
        let found: Vec<_> = regex!(r"(?m)^([0-9a-f]+) +([A-Za-z]) +(.+)$").captures_iter(&r.out).map(|m| (m[1].to_string(), m[2].to_string(), m[3].to_string())).collect();
        // C++ names as you wrote them
        let names = found.iter().map(|s| s.2.as_str()).collect::<Vec<_>>().join("\n");
        let pretty = self.builder.runs.capture(Capture::new("c++filt", vec![], &data_dir()).input(names).limit(30_000.0).keep(32 << 20)).await.out;
        let pretty: Vec<&str> = pretty.lines().collect();
        let start_up = regex!(r"^(_init|_fini|_start|__libc|_IO_|__TMC|__dso|__bss|__data|_edata|_end|__GNU|_DYNAMIC|_GLOBAL)");
        let row = |(i, (addr, kind, name)): (usize, &(String, String, String))| {
            let of = match kind.as_str() {
                "T" | "t" => "code",
                "D" | "d" => "data",
                "B" | "b" => "zeroed data",
                "R" | "r" => "read-only data",
                "W" => "code (weak)",
                "V" => "data (weak)",
                _ => return None,
            };
            let shown = pretty.get(i).filter(|p| !p.is_empty()).map_or(name.as_str(), |p| p);
            (!start_up.is_match(name)).then(|| json!({ "addr": addr, "type": kind, "name": name, "pretty": shown, "kind": of }))
        };
        Ok(json!({ "rows": found.iter().enumerate().filter_map(row).collect::<Vec<_>>() }))
    }

    /// Programs worth looking at, near a file: what was built from it, its
    /// project's, the sandbox's, and the three from the comparison
    fn binaries(&self, file: &str) -> Value {
        let mut found: Vec<(PathBuf, String)> = vec![];
        let mut add = |p: PathBuf, label: String| {
            if is_elf(&p) && !found.iter().any(|(f, _)| *f == p) {
                found.push((p, label));
            }
        };
        if !file.is_empty() {
            let f = expand(file);
            let alone = f.with_extension("");
            let label = format!("{} (this file, built on its own)", name(&alone));
            add(alone, label);
            let mut near: Vec<PathBuf> = fs::read_dir(f.parent().unwrap_or(&f)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| can_run(p)).collect();
            near.sort();
            near.into_iter().for_each(|p| {
                let label = name(&p);
                add(p, label);
            });
            for (name, program) in roots::cmake(&f).map(|root| self.builder.cmake_programs(&root)).unwrap_or_default() {
                add(program, format!("{name} (CMake)"));
            }
        }
        add(sandbox().join("scratch"), "scratch (the sandbox)".into());
        for (id, label, _) in VARIANTS {
            add(hardening_dir().join(format!("prog-{id}")), format!("hardening: {label}"));
        }
        json!({ "binaries": found.into_iter().map(|(path, label)| json!({ "path": path, "label": label })).collect::<Vec<_>>() })
    }

    async fn man(&self, page: &str) -> Result<Value, String> {
        let words: Vec<String> = page.split_whitespace().filter(|w| !w.starts_with('-') && regex!(r"^[A-Za-z0-9_.+:-]+$").is_match(w)).take(2).map(String::from).collect();
        if words.is_empty() {
            return Err("Which page?".into());
        }
        let run = Capture::new("man", words.clone(), &data_dir()).env("LC_ALL", "C").env("MANWIDTH", "88").env("MANPAGER", "cat").env("PAGER", "cat").env("MAN_KEEP_FORMATTING", "");
        let r = self.builder.runs.capture(run.limit(30_000.0).keep(32 << 20)).await;
        installed("man", &r)?;
        if r.out.contains("has been minimized") {
            return Err("This system's manual pages were removed to save space (a minimal Ubuntu). sudo unminimize puts them back; or install manpages-dev for the C library pages.".into());
        }
        let page = words.join(" ");
        if r.out.trim().is_empty() {
            let removed = ["man-db", "minimized"].iter().any(|s| r.err.contains(s));
            return Err(format!("No manual page for {page}{}", if removed { " (this system's man pages were removed: sudo unminimize, or install manpages-dev)" } else { "" }));
        }
        // bold and underlined are typed over, with a backspace: plain text
        Ok(json!({ "page": page, "text": regex!(".\u{8}").replace_all(&r.out, "") }))
    }
}

/// The tool ran, or how to get it
fn installed(tool: &str, r: &Captured) -> Result<(), String> {
    match &r.error {
        Some(e) if e.ends_with("ENOENT") => Err(format!("{tool}: not installed ({})", system::install_hint(tool))),
        Some(e) => Err(e.clone()),
        None => Ok(()),
    }
}

fn is_c(f: &Path) -> bool {
    f.extension().is_some_and(|e| e == "c")
}

fn can_run(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    p.is_file()
}

fn sandbox() -> PathBuf {
    data_dir().join("sandbox")
}

/// Where a target's things are kept: .fuzz/ next to it
struct Fuzzing {
    dir: PathBuf,
    name: String,
    exe: PathBuf,
    crashes: PathBuf,
    corpus: PathBuf,
}
impl Fuzzing {
    fn of(target: &Path) -> Self {
        let dir = target.parent().unwrap_or(target).to_path_buf();
        let (name, work) = (name(&target.with_extension("")), dir.join(".fuzz"));
        Fuzzing { exe: exe(work.join(&name)), crashes: work.join(format!("crashes-{name}")), corpus: work.join(format!("corpus-{name}")), dir, name }
    }
}

/// What the fuzzer found: the inputs, as hex and text, newest first
fn crashes(p: &Value) -> Result<Value, String> {
    let target = if p["source"].is_string() { sandbox().join("fuzz.c") } else { expand(p["file"].as_str().unwrap_or_default()) };
    let place = Fuzzing::of(&target);
    let Ok(files) = fs::read_dir(&place.crashes) else { return Ok(json!({ "dir": place.crashes, "crashes": [] })) };
    let mut found = vec![];
    for f in files.flatten() {
        let (path, name) = (f.path(), f.file_name().to_string_lossy().into_owned());
        let bytes = fs::read(&path).map_err(failed("open", &path))?;
        let when = f.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let ms = when.duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1e3);
        found.push((when, json!({ "file": path, "name": name, "size": bytes.len(), "kind": name.split('-').next(), "hex": hex(&bytes[..bytes.len().min(256)]), "mtime": ms })));
    }
    found.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    Ok(json!({ "dir": place.crashes, "exe": place.exe, "crashes": found.into_iter().map(|(_, c)| c).collect::<Vec<_>>() }))
}

fn hex(bytes: &[u8]) -> String {
    let row = |(i, row): (usize, &[u8])| {
        let numbers: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
        let shown: String = row.iter().map(|b| if (32..127).contains(b) { *b as char } else { '.' }).collect();
        format!("{:04x}  {:<47}  {shown}", i * 16, numbers.join(" "))
    };
    bytes.chunks(16).enumerate().map(row).collect::<Vec<_>>().join("\n")
}

/// A fuzz target to start from, for the function the cursor is in
fn fuzz_template(f: &Path, func: &str, signature: &str) -> Result<Value, String> {
    let func: String = func.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':').collect();
    if func.is_empty() {
        return Err("Put the cursor in the function to fuzz first".into());
    }
    let c = f.extension().is_some_and(|e| e == "c" || e == "h");
    let out = f.with_file_name(format!("fuzz_{}.{}", func.replace("::", "_"), if c { "c" } else { "cpp" }));
    if out.exists() {
        return Ok(json!({ "file": out, "existed": true }));
    }
    let params = signature.find('(').zip(signature.rfind(')')).filter(|(a, b)| a < b).map_or("", |(a, b)| &signature[a + 1..b]);
    let call = if regex!(r"(const\s+)?(char|uint8_t|unsigned char)\s*\*\s*\w*\s*,\s*size_t").is_match(params) {
        format!("{func}({}, size);", if params.contains("char") { "(const char *)data" } else { "data" })
    } else if regex!(r"^\s*(const\s+)?char\s*\*\s*\w*\s*$").is_match(params) {
        format!("/* the function wants a C string: make one that ends in '\\0' */\n    char *s = malloc(size + 1);\n    if (!s) return 0;\n    memcpy(s, data, size);\n    s[size] = '\\0';\n    {func}(s);\n    free(s);")
    } else {
        format!("/* TODO: turn data/size into arguments for {func}({params}) and call it */\n    (void)data; (void)size;")
    };
    let header = ["h", "hpp"].iter().map(|e| f.with_extension(e)).find(|h| h.exists());
    let declared = match header {
        Some(h) => format!("#include \"{}\"\n", name(&h)),
        None => format!("\n/* the function under test (or #include its header) */\n{}\n", declaration(signature, &func)),
    };
    let linkage = if c { "" } else { "extern \"C\" " };
    write(&out, &format!(
        "/* A fuzz target for {func}: libFuzzer calls this function over and over with\n * generated inputs, keeping the ones that reach new code, until a sanitizer\n * catches a crash. Security -> Fuzz this file (it builds with clang). */\n#include <stddef.h>\n#include <stdint.h>\n#include <stdlib.h>\n#include <string.h>\n{declared}\n{linkage}int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {{\n    {call}\n    return 0;   /* always 0: a crash is how a bug is reported */\n}}\n"
    ))?;
    Ok(json!({ "file": out, "existed": false }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn hex_rows() {
        assert_eq!(super::hex(b"AB\n0123456789abcdef"), "0000  41 42 0a 30 31 32 33 34 35 36 37 38 39 61 62 63  AB.0123456789abc\n0010  64 65 66                                         def");
    }
}
