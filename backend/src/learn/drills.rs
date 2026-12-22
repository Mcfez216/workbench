//! "Predict the output": you say what a program prints, then it's compiled
//! and run for real, so the answer is what happens here.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Learn, parsed};
use crate::build::single::Compile;
use crate::build::{exe, write};
use crate::paths::{data_dir, name, text};
use crate::run::Stream;

#[derive(Deserialize, Serialize)]
struct Drill {
    id: String,
    lang: String,
    topic: String,
    code: String,
    /// What it prints everywhere (the window doesn't get this)
    #[serde(skip_serializing)]
    #[cfg_attr(not(test), allow(dead_code))]
    answer: String,
    explain: String,
}

static DRILLS: LazyLock<Vec<Drill>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct File {
        drill: Vec<Drill>,
    }
    parsed::<File>(include_str!("../../learn/drills.toml")).drill
});

pub fn list() -> Value {
    json!(*DRILLS)
}

/// Without the spaces at the ends of lines, and the empty lines at the end
fn tidied(s: &str) -> String {
    s.replace('\r', "").split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end_matches('\n').into()
}

impl Learn {
    pub(super) async fn drill(&self, p: &Value) -> Result<Value, String> {
        let id = p["id"].as_str().unwrap_or_default();
        let d = DRILLS.iter().find(|d| d.id == id).ok_or(format!("No drill {id}"))?;
        let dir = data_dir().join("drills");
        std::fs::create_dir_all(&dir).map_err(crate::files::failed("mkdir", &dir))?;
        let c = d.lang == "c";
        let source = dir.join(format!("{id}.{}", if c { "c" } else { "cpp" }));
        write(&source, &d.code)?;
        let b = &self.builder;
        let title = format!("predict: {{cc}} {}", name(&source));
        let built = b.compile(Compile { files: &[source], dir: &dir, tc: b.toolchain(c, None, None), flags: vec![], more: &[], out: exe(dir.join(id)), title, quiet: true }).await?;
        if !built.ok {
            return Ok(json!({ "ok": false, "problems": built.problems, "output": "" }));
        }
        let r = b.tool(Stream::new(&text(&built.exe), vec![], &dir).title(format!("predict: {id}")).quiet().limit(5000.0)).await;
        let output = tidied(&r.output.unwrap_or_default());
        let right = p["guess"].as_str().map(|g| tidied(g) == output);
        Ok(json!({ "ok": true, "output": output, "right": right, "explain": d.explain }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_all_there() {
        assert!(DRILLS.len() > 20);
        assert!(DRILLS.iter().all(|d| ["c", "cpp"].contains(&d.lang.as_str()) && !d.answer.is_empty()));
        assert!(!list().to_string().contains("\"answer\""));
        assert_eq!(tidied("a  \r\n b\n\n"), "a\n b");
    }
}
