//! What reads your code without running it: clang-tidy, cppcheck, clippy; and
//! clang-format and rustfmt, for when clangd is off or still starting.

use std::path::Path;

use serde_json::{Value, json};

use super::single::is_c;
use super::{Builder, Params, cmake, is_rust, joined, told};
use crate::paths::{home, name, text};
use crate::roots;
use crate::run::{Capture, Stream};
use crate::system::{install_hint, which};

/// clang-tidy's checks, when neither Settings nor a .clang-tidy file says
const CHECKS: &str = "-*,clang-analyzer-*,bugprone-*,-bugprone-easily-swappable-parameters,performance-*,modernize-use-nullptr,modernize-use-override,modernize-loop-convert,cppcoreguidelines-pro-type-member-init,readability-container-size-empty";

impl Builder {
    pub(super) async fn tidy(&self, p: &Params) -> Result<Value, String> {
        let file = p.file()?;
        if is_rust(file) {
            return self.clippy(file).await;
        }
        let dir = file.parent().unwrap_or(file);
        let (root, home) = (roots::cmake(file), home());
        // the project's own compile commands, if this file is in them
        let build = root.as_deref().map(cmake::build_dir);
        let spelled = json!(text(file).replace('\\', "/")).to_string();
        let known = build.filter(|b| std::fs::read_to_string(b.join("compile_commands.json")).is_ok_and(|t| t.contains(&spelled)));
        let top = root.as_deref().unwrap_or(&home);
        let up_to_top = dir.ancestors().take_while(|d| !dir.starts_with(top) || d.starts_with(top));
        let own_file = up_to_top.into_iter().any(|d| d.join(".clang-tidy").exists());
        let set = self.config.text("/tidy/checks");
        let checks = p.checks.as_deref().filter(|c| !c.is_empty()).or(Some(set.as_str()).filter(|c| !c.is_empty())).or((!own_file).then_some(CHECKS));

        let mut args = vec!["--quiet".to_string()];
        args.extend(checks.map(|c| format!("--checks={c}")));
        match known {
            Some(build) => args.extend(["-p".into(), text(&build), text(file)]),
            None => {
                args.extend([text(file), "--".into(), format!("-std={}", self.toolchain(is_c(file), None, None).std)]);
                args.extend(is_c(file).then(|| "-xc".into()));
            }
        }
        let run = Stream::new("clang-tidy", args, root.as_deref().unwrap_or(dir)).title(format!("clang-tidy {}", name(file))).source("clang-tidy");
        let r = self.tool(run).await;
        Ok(joined([told(&r), json!({ "clean": !r.problems.iter().any(|p| Path::new(&p.file) == file) })]))
    }

    pub(super) async fn cppcheck(&self, p: &Params) -> Result<Value, String> {
        let file = p.file()?;
        let c = is_c(file) || file.extension().is_some_and(|e| e == "h") && self.config.text("/language") == "c";
        // it knows up to c++20 and c11 for sure
        let std = self.toolchain(is_c(file), None, None).std;
        let std = match std.as_str() {
            "c++23" => "c++20",
            "c17" | "c2x" => "c11",
            other => other,
        };
        let mut args = vec!["--enable=warning,style,performance,portability".into(), format!("--std={std}")];
        args.extend(c.then(|| "--language=c".into()));
        args.extend(["--inline-suppr", "--quiet", "--template={file}:{line}:{column}: {severity}: {message} [{id}]", &text(file)].map(String::from));
        let r = self.tool(Stream::new("cppcheck", args, file.parent().unwrap_or(file)).title(format!("cppcheck {}", name(file))).source("cppcheck")).await;
        Ok(joined([told(&r), json!({ "clean": r.problems.is_empty() })]))
    }

    /// The text, tidied up. It finds the project's .clang-format by itself.
    pub(super) async fn format(&self, p: &Params) -> Result<String, String> {
        let file = p.file()?;
        if is_rust(file) {
            return self.rustfmt(&p.text).await;
        }
        if which("clang-format").is_none() {
            return Err(format!("clang-format is not installed ({})", install_hint("clang-format")));
        }
        let args = vec![format!("--assume-filename={}", text(file)), "--fallback-style=LLVM".into()];
        let r = self.runs.capture(Capture::new("clang-format", args, file.parent().unwrap_or(file)).input(p.text.clone())).await;
        match r.code {
            Some(0) => Ok(r.out),
            _ if r.err.trim().is_empty() => Err("clang-format couldn't format it".into()),
            _ => Err(r.err.trim().into()),
        }
    }
}
