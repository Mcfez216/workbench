//! Good habits, made easy:
//!   Checkpoints   one button saves everything as it is (git, without the
//!                 staging); "go back" returns to any checkpoint, after saving
//!                 the present one, so nothing is ever lost
//!   Journal       JOURNAL.md in the project: today's heading, Did / Learned /
//!                 Stuck on / Next. The Next line is what "Where was I?" shows
//!   Tests         a test file for the function under the cursor, added to
//!                 CMake when the project has one

use js_sys::Date;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{CustomEvent, Event};

use crate::app::{self, get};
use crate::dom::{callback, p, window};

const DID: &str = "- Did: ";

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn tell(what: &str) {
    app::toast(what, "info", 3500);
}

/// The project of the file you're in, or the folder that's open
async fn place() -> Result<Option<String>, String> {
    let Some(file) = app::cursor().map(|c| c.file).filter(|f| !f.is_empty()) else { return Ok(app::workspace()) };
    let r = app::call("cmake.root", json!({ "file": file })).await?;
    Ok(r["root"].as_str().map(String::from).or_else(|| Some(file.rsplit_once('/')?.0.into())))
}

/// How the last run went, if it was within the hour
async fn last_run() -> &'static str {
    let run = app::remembered("where.run", Value::Null).await;
    match run["at"].as_f64() {
        Some(at) if Date::now() - at <= 3_600_000.0 => if run["ok"] == true { "green" } else { "red" },
        _ => "unknown",
    }
}

fn git_changed() {
    if let Ok(e) = Event::new("cpw-git") {
        let _ = window().dispatch_event(&e);
    }
}

async fn checkpoint() -> Result<(), String> {
    app::run_and_wait("file.saveAll").await;
    let Some(cwd) = place().await? else {
        tell("Open a file or a folder first");
        return Ok(());
    };
    let hint = "Everything in the project is saved as it is now. You can come back to it any time (Checkpoints → Go back).";
    let Some(note) = app::prompt("Save a checkpoint", "What is it? (optional)", "", "e.g. step 2 passes", hint).await else { return Ok(()) };
    let status = last_run().await;
    let mut r = app::call("git.checkpoint", json!({ "cwd": cwd, "note": note, "status": status })).await?;
    if r["needRepo"] == true {
        let question = format!("{} isn't a git repository yet. Make it one, so checkpoints can be kept? (A hidden .git folder; your files don't change.)", app::path_text(&cwd));
        if app::ask("Start keeping checkpoints", "", p(&question), &[("Cancel", "no"), ("Yes, start", "yes")]).await.as_deref() != Some("yes") {
            return Ok(());
        }
        r = app::call("git.checkpoint", json!({ "cwd": cwd, "note": note, "status": status, "init": true })).await?;
    }
    if r["nothing"] == true {
        tell("Nothing changed since the last checkpoint.");
        return Ok(());
    }
    app::toast(&format!("Checkpoint {} saved{}.", text(&r, "hash"), if status == "green" { " (everything passing)" } else { "" }), "ok", 3500);
    git_changed();
    Ok(())
}

async fn go_back() -> Result<(), String> {
    let cwd = place().await?;
    let r = app::call("git.checkpoints", json!({ "cwd": cwd })).await?;
    let list = r["list"].as_array().map_or(&[][..], Vec::as_slice);
    if r["root"].is_null() || list.is_empty() {
        tell("No checkpoints here yet: save one first.");
        return Ok(());
    }
    let rows: Vec<(String, String)> = list
        .iter()
        .map(|c| {
            let passed = match text(c, "status") {
                "green" => "✓ ",
                "red" => "✗ ",
                _ => "",
            };
            (format!("{passed}{}", text(c, "subject")), format!("{} · {}", app::ago(c["time"].as_f64().unwrap_or(0.0)), text(c, "hash")))
        })
        .collect();
    let Some(i) = app::pick("Go back to...", &rows).await else { return Ok(()) };
    let hash = text(&list[i], "hash");
    let question = format!("Put every file back as it was at {hash}? What you have now is saved as a checkpoint first, so you can come forward again.");
    if app::ask("Go back", "", p(&question), &[("Cancel", "no"), ("Go back", "yes")]).await.as_deref() != Some("yes") {
        return Ok(());
    }
    let g = app::call("git.goBack", json!({ "cwd": cwd, "hash": hash })).await?;
    // open files show what's on disk now
    app::reload_files(text(&g, "root")).await?;
    app::toast(&format!("Back at {hash}. (Where you were is checkpoint {}.)", g["saved"].as_str().unwrap_or("saved")), "ok", 7000);
    git_changed();
    Ok(())
}

// ---- journal

/// With today's heading at the end, if it isn't there yet
fn with_today(journal: &str, day: &str) -> Option<String> {
    let heading = format!("## {day}");
    (!journal.contains(&heading)).then(|| format!("{}\n\n{heading}\n\n{DID}\n- Learned: \n- Stuck on: \n- Next: \n", journal.trim_end()))
}

/// The last "Next:" with something after it
fn next(journal: &str) -> Option<&str> {
    journal.lines().filter_map(|l| Some(l.strip_prefix("- Next:")?.trim())).rfind(|n| !n.is_empty())
}

async fn journal() -> Result<(), String> {
    let Some(root) = place().await? else {
        tell("Open a file or a folder first");
        return Ok(());
    };
    let file = format!("{root}/JOURNAL.md");
    let d = Date::new_0();
    let day = format!("{}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date());
    let there = app::call("files.stat", json!({ "file": file })).await?["exists"] == true;
    let before = if there {
        text(&app::call("files.read", json!({ "file": file })).await?, "text").to_string()
    } else {
        format!("# Journal: {}\n\nA few lines a day: what you did, what you learned, where you got stuck, what's next.\nThe \"Next\" line shows up in \"Where was I?\".\n", name(&root))
    };
    if let Some(now) = with_today(&before, &day) {
        app::call("files.write", json!({ "file": file, "text": now })).await?;
    }
    app::open_beside(&file, DID).await
}

/// The last "Next:" in a journal becomes the note in "Where was I?"
async fn journal_saved(file: String) {
    if let Ok(r) = app::call("files.read", json!({ "file": file })).await
        && let Some(n) = next(text(&r, "text"))
    {
        app::remember("where.next", &json!(n));
    }
}

// ---- a test for this function

async fn test_function() -> Result<(), String> {
    let Some(file) = app::cursor().map(|c| c.file).filter(|f| !f.is_empty()) else {
        tell("Open the file with the function in it");
        return Ok(());
    };
    let f = app::function_here();
    if f.is_null() {
        tell("Put the cursor inside the function you want to test");
        return Ok(());
    }
    let r = app::call("project.testFor", json!({ "file": file, "func": f["name"], "signature": f["signature"] })).await?;
    let made = text(&r, "file");
    app::open_file(made).await?;
    let how = if r["cmake"] == true { ", and added it to CMakeLists.txt (F9 builds it, F7 runs it)" } else { ": compile it together with the file it tests" };
    let said = if r["existed"] == true { "That test file is already there.".into() } else { format!("Made {}{how}.", name(made)) };
    app::toast(&said, "ok", 8000);
    Ok(())
}

pub fn init() {
    app::command("git.checkpoint", "Save a checkpoint", &[], false, checkpoint);
    app::command("git.goBack", "Go back to a checkpoint...", &[], false, go_back);
    app::command("journal.open", "Project journal (today)", &[], false, journal);
    app::command("test.forFunction", "Write a test for this function", &[], false, test_function);
    let saved = callback(|e: Event| {
        let file = get(&e.unchecked_ref::<CustomEvent>().detail(), "file").as_string().unwrap_or_default();
        if file.ends_with("/JOURNAL.md") {
            spawn_local(journal_saved(file));
        }
    });
    let _ = window().add_event_listener_with_callback("cpw-saved", &saved);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_in_the_journal() {
        let one = with_today("# Journal: x\n\n\n", "2026-12-26").unwrap();
        assert_eq!(one, "# Journal: x\n\n## 2026-12-26\n\n- Did: \n- Learned: \n- Stuck on: \n- Next: \n");
        assert_eq!((with_today(&one, "2026-12-26"), next(&one)), (None, None));
        assert_eq!(next("- Next: one\n- Next:   two \n- Next: \n"), Some("two"));
    }
}
