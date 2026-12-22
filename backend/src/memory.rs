//! The memory view: a small C or C++ program, run under gdb a line at a time.
//! At each step we keep every function's variables (type, value, address,
//! size) and what the pointers point at: another variable, something on the
//! heap, or nothing. The window draws boxes and arrows from that, and lets
//! you step through it forwards and backwards.
//!
//! It's built with -O0 and no sanitizers, so that variables are where the
//! source says and addresses are the real ones.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

use crate::build::{Builder, exe, write};
use crate::files::failed;
use crate::gdb::{Gdb, News};
use crate::paths::{data_dir, text};
use crate::rpc::{Answer, answer};
use crate::run::{Stream, whole_env};
use crate::system;

/// Enough for exercises and the sandbox. It isn't meant for big programs.
const MAX_STEPS: usize = 300;
/// A program that hasn't reached its next line by now is waiting for input
const PATIENCE: Duration = Duration::from_secs(15);

/// A program stopped at a line
#[derive(Serialize)]
struct Step {
    line: Option<u64>,
    frames: Vec<Frame>,
    heap: Vec<Heap>,
    /// Why, when it's stopped for good
    note: Option<String>,
    /// What it has printed so far
    stdout: String,
}

/// A function that's running
#[derive(Serialize)]
struct Frame {
    func: String,
    line: u64,
    /// gdb's number for it: 0 is the innermost
    level: usize,
    vars: Vec<Variable>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Variable {
    name: String,
    #[serde(rename = "type")]
    of: String,
    value: Option<String>,
    /// It's a parameter
    arg: bool,
    #[serde(serialize_with = "hex")]
    addr: Option<u64>,
    size: u64,
    /// A pointer, and where it points
    #[serde(serialize_with = "hex", skip_serializing_if = "Option::is_none")]
    ptr: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_null: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<Target>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Target {
    /// Another variable, or the inside of one (an array, a struct)
    Var { level: usize, name: String, offset: u64 },
    Heap { addr: String },
}

/// Something a pointer points at that isn't a variable
#[derive(Serialize)]
struct Heap {
    addr: String,
    #[serde(rename = "type")]
    of: String,
    value: String,
}

fn hex<S: serde::Serializer>(address: &Option<u64>, s: S) -> Result<S::Ok, S::Error> {
    address.map(|a| format!("{a:#x}")).serialize(s)
}

pub async fn trace(params: &str, builder: &Builder) -> Answer {
    let p: Value = serde_json::from_str(params).map_err(|e| format!("memviz.trace: {e}"))?;
    let gdb = system::gdb();
    if system::which(&gdb).is_none() {
        return Err(format!("The memory view needs gdb ({})", system::install_hint("gdb")));
    }
    let (c, dir) = (p["lang"] != "cpp", data_dir().join("memviz"));
    fs::create_dir_all(&dir).map_err(failed("mkdir", &dir))?;
    let tc = builder.toolchain(c, None, None);
    let src = dir.join(if c { "viz.c" } else { "viz.cpp" });
    write(&src, p["source"].as_str().unwrap_or_default())?;

    // no buffer, so that what it prints appears at the step that printed it
    let (setup, object, program) = (dir.join("viz-init.c"), dir.join("viz-init.o"), exe(dir.join("viz")));
    write(&setup, "#include <stdio.h>\n__attribute__((constructor)) static void cpw_unbuffered(void) { setvbuf(stdout, NULL, _IONBF, 0); }\n")?;
    let cc = if c { &tc.cc } else if tc.cc == "clang++" { "clang" } else { "gcc" };
    let args = vec!["-c".into(), "-o".into(), text(&object), text(&setup)];
    let r = builder.tool(Stream::new(cc, args, &dir).quiet()).await;
    if r.code != 0 {
        return Err(r.output.unwrap_or_default());
    }
    let mut args = [&format!("-std={}", tc.std), "-g", "-O0", "-fno-inline", "-fno-omit-frame-pointer", "-o", &text(&program), &text(&src), &text(&object)].map(String::from).to_vec();
    args.extend(c.then(|| "-lm".into()));
    let built = builder.tool(Stream::new(&tc.cc, args, &dir).title(format!("memory view: {}", tc.cc))).await;
    if built.code != 0 {
        return answer(json!({ "compiled": false, "problems": built.problems, "steps": [] }));
    }
    write(&dir.join("viz-in.txt"), p["input"].as_str().unwrap_or_default())?;
    let printed = dir.join("viz-out.txt");
    write(&printed, "")?;

    let mut env = whole_env();
    env.insert("LC_ALL".into(), "C".into());
    let (tell, stops) = unbounded_channel();
    let gdb = Gdb::start(&gdb, &text(&dir), &env, move |news| {
        let _ = match news {
            News::Record(kind, body) if kind == "stopped" => tell.send(body),
            News::Exited => tell.send(json!({ "reason": "gdb-exited" })),
            _ => Ok(()),
        };
    })?;
    let mut t = Tracer { gdb, stops, src: src.clone(), printed: printed.clone() };
    let traced = t.steps(&program).await;
    t.gdb.quit();
    let (steps, end) = traced?;
    answer(json!({ "compiled": true, "problems": built.problems, "steps": steps, "end": end, "stdout": read(&printed), "file": src }))
}

fn read(file: &Path) -> String {
    fs::read(file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// Text as gdb wants it in a command
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', r"\\").replace('"', "\\\""))
}

/// The first 0x... in a value, such as `(int *) 0x5555 <x>`
fn address(value: &str) -> Option<u64> {
    let digits = &value[value.find("0x")? + 2..];
    let end = digits.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(digits.len());
    u64::from_str_radix(&digits[..end], 16).ok()
}

/// `int *` -> `int`: what a pointer of this type points at
fn pointed_at(of: &str) -> Option<&str> {
    let of = of.trim_end();
    let of = of.strip_suffix("const").unwrap_or(of).trim_end();
    of.strip_suffix('*').map(str::trim)
}

struct Tracer {
    gdb: Gdb,
    /// Each time the program stops
    stops: UnboundedReceiver<Value>,
    src: PathBuf,
    printed: PathBuf,
}

impl Tracer {
    /// Set it going, until it stops again
    async fn go(&mut self, command: &str) -> Result<Value, String> {
        while self.stops.try_recv().is_ok() {}
        self.gdb.ask(command).await?;
        Ok(timeout(PATIENCE, self.stops.recv()).await.map_or(json!({ "reason": "timeout" }), |stop| stop.unwrap_or(json!({ "reason": "gdb-exited" }))))
    }

    fn in_src(&self, frame: &Value) -> bool {
        frame["fullname"].as_str().is_some_and(|f| f.replace('\\', "/") == text(&self.src).replace('\\', "/"))
    }

    async fn steps(&mut self, program: &Path) -> Result<(Vec<Step>, String), String> {
        self.gdb.ask(&format!("-file-exec-and-symbols {}", quoted(&text(program)))).await?;
        for set in ["confirm off", "print pretty off", "print elements 40", "width 0"] {
            self.gdb.ask(&format!("-gdb-set {set}")).await?;
        }
        self.gdb.ask("-exec-arguments <viz-in.txt >viz-out.txt").await?;
        self.gdb.ask("-break-insert -f main").await?;
        let gone = |_| json!({ "reason": "gdb-exited" });
        let mut stop = self.go("-exec-run").await?;
        let mut steps: Vec<Step> = vec![];
        while steps.len() < MAX_STEPS {
            let why = stop["reason"].as_str().unwrap_or_default().to_string();
            let said = |key: &str| stop[key].as_str().unwrap_or_default().to_string();
            match why.as_str() {
                "exited" => return Ok((steps, format!("exited with code {}", u32::from_str_radix(&said("exit-code"), 8).unwrap_or(1)))),
                "signal-received" => {
                    steps.push(self.look(Some(format!("stopped by {}: {}", said("signal-name"), said("signal-meaning")))).await?);
                    return Ok((steps, format!("crashed ({})", said("signal-meaning"))));
                }
                "timeout" => return Ok((steps, "waiting for input (give it some in the Input box)".into())),
                w if w == "gdb-exited" || w.starts_with("exited") => return Ok((steps, "finished".into())),
                _ => {}
            }
            if !self.in_src(&stop["frame"]) {
                // inside the library (printf, std::vector...): back out to your code
                stop = self.go("-exec-finish").await.unwrap_or_else(gone);
                continue;
            }
            let now = self.look(None).await?;
            // into a library call and out again is the same line twice: keep the newer
            if steps.last().is_some_and(|last| last.line == now.line && last.frames.len() == now.frames.len()) {
                steps.pop();
            }
            steps.push(now);
            stop = self.go("-exec-step").await.unwrap_or_else(gone);
        }
        Ok((steps, format!("stopped after {MAX_STEPS} steps")))
    }

    async fn value(&self, level: usize, expression: &str) -> Option<String> {
        let r = self.gdb.ask(&format!("-data-evaluate-expression --frame {level} --thread 1 {}", quoted(expression))).await;
        r.ok()?["value"].as_str().map(String::from)
    }

    /// Everything there is to see where it stands now
    async fn look(&self, note: Option<String>) -> Result<Step, String> {
        let stack = self.gdb.ask("-stack-list-frames --thread 1").await?;
        let line = |f: &Value| f["line"].as_str().and_then(|l| l.parse().ok());
        let mut frames = vec![];
        for (level, f) in stack["stack"].as_array().into_iter().flatten().enumerate().filter(|(_, f)| self.in_src(f)) {
            let vars = self.gdb.ask(&format!("-stack-list-variables --thread 1 --frame {level} --simple-values")).await.unwrap_or_default();
            let mut rows = vec![];
            for v in vars["variables"].as_array().into_iter().flatten() {
                rows.push(self.variable(level, v).await);
            }
            frames.push(Frame { func: f["func"].as_str().unwrap_or("?").into(), line: line(f).unwrap_or(0), level, vars: rows });
        }
        let heap = self.follow(&mut frames).await;
        let all = read(&self.printed);
        let stdout = all.chars().skip(all.chars().count().saturating_sub(4000)).collect();
        Ok(Step { line: frames.first().map(|f| f.line), frames, heap, note, stdout })
    }

    async fn variable(&self, level: usize, v: &Value) -> Variable {
        let of = |key: &str| v[key].as_str().map(String::from);
        let name = of("name").unwrap_or_default();
        // gdb leaves out the values of arrays and structs
        let value = match of("value") {
            Some(value) => Some(value),
            None => self.value(level, &name).await,
        };
        let addr = self.value(level, &format!("&{name}")).await.as_deref().and_then(address);
        let size = self.value(level, &format!("sizeof({name})")).await.and_then(|s| s.parse().ok()).unwrap_or(0);
        let kind = of("type").unwrap_or_default();
        let ptr = pointed_at(&kind).and(value.as_deref()).and_then(address);
        Variable { is_null: ptr == Some(0), arg: v["arg"] == "1", of: kind, name, value, addr, size, ptr, target: None }
    }

    /// Where each pointer goes: a variable we have, or else memory that gets a
    /// box of its own
    async fn follow(&self, frames: &mut [Frame]) -> Vec<Heap> {
        let known: Vec<(u64, u64, usize, String)> = frames.iter().flat_map(|f| f.vars.iter().filter_map(|v| Some((v.addr?, v.size.max(1), f.level, v.name.clone())))).collect();
        let mut heap: Vec<Heap> = vec![];
        for f in frames {
            for v in &mut f.vars {
                let Some(to) = v.ptr.filter(|p| *p != 0) else { continue };
                if let Some((addr, _, level, name)) = known.iter().find(|(addr, size, ..)| to >= *addr && to - addr < *size) {
                    v.target = Some(Target::Var { level: *level, name: name.clone(), offset: to - addr });
                    continue;
                }
                let addr = format!("{to:#x}");
                if !heap.iter().any(|h| h.addr == addr) {
                    let base = pointed_at(&v.of).unwrap_or_default();
                    let plain = base.trim_start_matches("const ").trim_start_matches("unsigned ");
                    let value = if base.ends_with("char") {
                        // gdb has shown the text already
                        v.value.as_deref().and_then(|s| Some(s[s.find('"')?..=s.rfind('"')?].to_string())).filter(|s| s.len() > 1)
                    } else if plain == "void" || v.of.contains("(*)") {
                        None
                    } else {
                        let of = v.of.split_whitespace().filter(|w| *w != "const").collect::<Vec<_>>().join(" ");
                        self.value(f.level, &format!("*({of}){addr}")).await
                    };
                    heap.push(Heap { addr: addr.clone(), of: base.into(), value: value.unwrap_or("?".into()) });
                }
                v.target = Some(Target::Heap { addr });
            }
        }
        heap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_gdb_says() {
        assert_eq!(address("(int *) 0x7ffd10 <x+4>"), Some(0x7ffd10));
        assert_eq!(address("{1, 2}"), None);
        assert_eq!(pointed_at("const char *"), Some("const char"));
        assert_eq!(pointed_at("int * const"), Some("int"));
        assert_eq!(pointed_at("int **"), Some("int *"));
        assert_eq!(pointed_at("int [3]"), None);
        assert_eq!(quoted(r#"a["\n"]"#), r#""a[\"\\n\"]""#);
    }
}
