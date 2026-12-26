//! Help → Check for updates, and the ▲ in the status line when there's a
//! newer MHDE. The backend looks (backend/src/update.rs); this asks you, and
//! closes the app for the installer, with the usual question about unsaved
//! files.

use std::cell::Cell;

use js_sys::Date;
use serde_json::{Value, json};

use crate::app::{self, Status};
use crate::desktop::{in_window, quit};
use crate::dom::{el, link, p};

const LOOK_EVERY: f64 = 12.0 * 3600.0 * 1000.0;

fn badge(there: bool) {
    let text = if there { "▲ Update" } else { "" };
    app::status("update", text, Status { order: 1, title: "There's a newer MHDE: click to see what changed", click: Some("app.update"), ..Default::default() });
}

async fn check() -> Result<(), String> {
    app::toast("Looking for a newer MHDE...", "info", 2500);
    let found = match app::call("update.check", json!({})).await {
        Ok(f) => f,
        Err(e) => {
            app::toast(&e, "error", 9000);
            return Ok(());
        }
    };
    let there = found["available"] == true;
    badge(there);
    if there {
        return offer(&found).await;
    }
    let source = found["kind"] == "source";
    let page = found["page"].as_str().unwrap_or("");
    app::say(
        "Updates",
        el("div").kid((
            p(if source { "This copy was made from the source code, so it can't update itself." } else { "You have the newest MHDE." }),
            source.then(|| el("p").kid(link("", page, "The newest ready-made one for Windows"))),
        )),
    )
    .await;
    Ok(())
}

async fn failed(why: &str, page: &str) {
    let body = el("div").kid((p(why).class("update-failed"), el("p").kid(("The one you have still works. You can also ", link("", page, "download the new one yourself"), "."))));
    app::say("MHDE wasn't updated", body).await;
}

async fn offer(found: &Value) -> Result<(), String> {
    let page = found["page"].as_str().unwrap_or("");
    let changes: Vec<&str> = found["changes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let list = el("ul").attr("style", "max-height: 40vh; overflow: auto").kid(changes.iter().take(12).map(|c| el("li").kid(*c)).collect::<Vec<_>>());
    if changes.len() > 12 {
        list.add(el("li").class("muted").kid(format!("and {} more", changes.len() - 12)));
    }
    let what = if found["kind"] == "ready" {
        let megabytes = (found["size"].as_f64().unwrap_or(0.0) / 1e6).round().max(1.0);
        format!("It downloads {megabytes} MB, closes MHDE, installs, and opens it again: a minute or two. Your settings, notes and code aren't touched.")
    } else {
        "It runs git pull in MHDE's folder. The next start compiles what changed.".into()
    };
    let body = el("div").kid((p("What changed since yours:"), list, p(&what).class("muted")));
    if app::ask("There's a newer MHDE", "44em", body, &[("Later", "no"), ("Update now", "yes")]).await.as_deref() != Some("yes") {
        return Ok(());
    }
    app::status("update", "▲ Downloading...", Status { order: 1, ..Default::default() });
    let got = app::call("update.get", json!({})).await;
    badge(true);
    let got = match got {
        Ok(got) => got,
        Err(e) => {
            failed(&e, page).await;
            return Ok(());
        }
    };
    if got["restart"] == true {
        badge(false);
        app::toast("Updated. Close MHDE and start it again to use the new one.", "ok", 15000);
        return Ok(());
    }
    let install = async { app::call("update.install", json!({})).await.map(drop) };
    let done = if in_window() { quit(Some(Box::pin(install))).await } else { install.await };
    match done {
        Err(e) => failed(&e, page).await,
        Ok(()) if !in_window() => app::say("Ready", p("The installer is waiting in its own window: close this one, and it goes on.")).await,
        Ok(()) => {}
    }
    Ok(())
}

pub fn init() {
    thread_local!(static BUSY: Cell<bool> = const { Cell::new(false) });
    app::command("app.update", "Check for updates...", &[], false, || async {
        if BUSY.replace(true) {
            return Ok(());
        }
        let done = check().await;
        BUSY.set(false);
        done
    });
}

/// A quiet look twice a day at most
pub async fn look() {
    let last = app::remembered("update.looked", json!(0)).await.as_f64().unwrap_or(0.0);
    if Date::now() - last < LOOK_EVERY {
        return;
    }
    // offline: another time
    if let Ok(found) = app::call("update.check", json!({})).await {
        let there = found["available"] == true;
        badge(there);
        // when there is one, look again next time, so the ▲ comes back
        if !there {
            app::remember("update.looked", &json!(Date::now()));
        }
    }
}
