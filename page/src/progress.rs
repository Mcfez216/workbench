//! The progress map: every topic, how far you are in it, and what you did
//! on each of the last four weeks. No streaks, nothing to lose: a day off
//! is just a day off.

use js_sys::Date;
use serde_json::{Value, json};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

use crate::app::{self, Tab, s};
use crate::dom::{El, button, div, el, p};

pub fn init() {
    app::command("learn.progress", "Progress map", &[], false, || async {
        let page = div("page progress");
        let again = page.clone();
        app::open_tab(Tab { id: "progress", kind: "progress", title: "Progress", again: Some("learn.progress") }, move |tab| tab.add(page), move || spawn_local(fill(again.clone())));
        Ok(())
    });
}

async fn fill(page: El) {
    let sum = match app::call("progress.summary", json!({})).await {
        Ok(sum) => sum,
        Err(e) => return app::toast(&e, "error", 6000),
    };
    page.clear();
    let done = n(&sum["totals"]["done"]);
    page.add(el("h1").kid("Progress"));
    page.add(p(&format!("{done} exercise{} done, {} under way, out of {}.", s(done), n(&sum["totals"]["started"]), n(&sum["totals"]["all"]))));
    page.add(p("Filled: done. Half: started. Empty: not yet. Click one to open it; they don't have to go in order.").class("muted small"));
    let topics = sum["topics"].as_array().cloned().unwrap_or_default();
    let mut tracks: Vec<&str> = vec![];
    for t in topics.iter().filter_map(|t| t["track"].as_str()) {
        if !tracks.contains(&t) {
            tracks.push(t);
        }
    }
    for track in tracks {
        let grid = div("topic-grid");
        for t in topics.iter().filter(|t| t["track"] == track) {
            let exercises = t["exercises"].as_array().map_or(&[][..], Vec::as_slice);
            let all = t["done"].as_u64() == Some(exercises.len() as u64);
            grid.add(div(if all { "topic all" } else { "topic" }).kid((div("topic-name").kid(t["topic"].as_str().unwrap_or("")), div("topic-ex").kid(exercises.iter().map(pip).collect::<Vec<_>>()))));
        }
        page.add((el("h2").kid(track), grid));
    }
    page.add((el("h2").kid("The last four weeks"), four_weeks(&sum["days"])));
    let days = || sum["days"].as_object().into_iter().flat_map(|d| d.values());
    let (steps, minutes) = (days().map(|d| n(&d["steps"])).sum::<u64>(), days().map(|d| n(&d["minutes"])).sum::<u64>());
    let focus = if minutes > 0 { format!(", {minutes} minutes in focus mode") } else { String::new() };
    page.add(p(&format!("Altogether: {steps} step{} finished{focus}.", s(steps))).class("muted"));
}

fn n(v: &Value) -> u64 {
    v.as_f64().unwrap_or(0.0) as u64
}

fn pip(e: &Value) -> El {
    let (done, step, steps) = (e["done"] == true, n(&e["step"]), n(&e["steps"]));
    let title = e["title"].as_str().unwrap_or("");
    let how = if done { "done".into() } else { format!("step {} of {steps}", (step + 1).min(steps)) };
    let id = e["id"].as_str().unwrap_or("").to_string();
    let class = if done { "pip done" } else if step > 0 { "pip half" } else { "pip none" };
    button(class, title).tip(&format!("{title}: {how}")).click(move || app::run_with("exercise.open", &id))
}

/// Oldest first
fn four_weeks(days: &Value) -> El {
    let list: Vec<_> = (0..28)
        .rev()
        .map(|ago| {
            let d = Date::new(&JsValue::from(Date::now() - f64::from(ago) * 86_400_000.0));
            let key = format!("{}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date());
            (ago, d, days[key].clone())
        })
        .collect();
    let most = list.iter().map(|x| n(&x.2["steps"])).max().unwrap_or(0).max(1);
    let bars = div("day-bars").attr("role", "img").attr("aria-label", "Steps finished each day");
    for (ago, d, v) in list {
        let (steps, checks, minutes) = (n(&v["steps"]), n(&v["checks"]), n(&v["minutes"]));
        let focused = if minutes > 0 { format!(", {minutes} min focused") } else { String::new() };
        let label = if d.get_date() == 1 || ago == 0 || ago == 27 { format!("{}/{}", d.get_date(), d.get_month() + 1) } else { String::new() };
        let height = (steps as f64 / most as f64 * 100.0).round();
        bars.add(
            div("day")
                .tip(&format!("{}: {steps} step{}, {checks} check{}{focused}", String::from(d.to_date_string()), s(steps), s(checks)))
                .kid((div("day-bar").attr("style", &format!("height: {height}%")), div("day-label").kid(label))),
        );
    }
    bars
}
