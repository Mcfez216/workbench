//! Revise: flashcards from the vaults (every check-yourself question, every
//! "Why this matters", the cheat-sheet tables) with a simple Leitner box
//! schedule, so the ones you know come back less often and the ones you
//! don't come back tomorrow.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use js_sys::{Date, Math};
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Event, HtmlSelectElement, KeyboardEvent};

use crate::app::{self, Tab};
use crate::dom::{El, button, div, el, link_to, p, span};

/// Box -> days until it comes back
const DAYS: [f64; 6] = [0.0, 1.0, 3.0, 7.0, 16.0, 35.0];
const HOUR: f64 = 3_600_000.0;
const DECKS: [(&str, &str); 4] = [("questions", "Check-yourself questions"), ("why", "Why this matters"), ("reference", "Cheat-sheet tables"), ("mistakes", "Your mistakes")];

/// The name its box is kept under. It has to stay the same, or everyone's
/// progress is gone.
fn card_id(deck: &str, note: &str, question: &str) -> String {
    let mut x = 0i32;
    for ch in [deck, note, question].iter().flat_map(|s| s.chars()) {
        x = x.wrapping_mul(31).wrapping_add(i32::from(ch.encode_utf16(&mut [0; 2])[0]));
    }
    let (mut n, mut digits) = (x as u32, vec![]);
    loop {
        digits.push(char::from_digit(n % 36, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    deck.chars().take(1).chain(digits.into_iter().rev()).collect()
}

/// Which box a card goes to: 0 again, 1 hard, 2 got it
fn moved(from: u64, grade: u8) -> u64 {
    match grade {
        0 => 0,
        1 => from.max(1),
        _ => (from + 1).min(DAYS.len() as u64 - 1),
    }
}

struct Revise {
    data: Value,
    /// By card: { box, due }
    boxes: Value,
    vaults: usize,
    deck: El,
    phase: El,
    vault: El,
    counts: El,
    stage: El,
    queue: VecDeque<Value>,
    card: Option<Value>,
    shown: bool,
}
type Shared = Rc<RefCell<Revise>>;

fn chosen(menu: &El) -> String {
    menu.is::<HtmlSelectElement>().value()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn menu(label: &str, now: &str, options: impl Iterator<Item = (String, String)>) -> El {
    let s = el("select").class("field").attr("aria-label", label);
    for (value, name) in options {
        let option = el("option").attr("value", &value).kid(name);
        s.add(if value == now { option.attr("selected", "") } else { option });
    }
    s
}

async fn fill(tab: El) {
    // the vaults' decks (if there are vaults), plus one made from your own mistakes
    let mut data = app::call("guides.cards", json!({})).await.unwrap_or_else(|_| json!({}));
    data["mistakes"] = app::mistake_cards().await;
    let boxes = app::remembered("revise.boxes", json!({})).await;
    let opts = app::remembered("revise.opts", json!({})).await;
    let count = |deck: &str| data[deck].as_array().map_or(0, Vec::len);
    let vaults = data["vaults"].as_array().cloned().unwrap_or_default();
    let before = |key: &str, usual: &str| opts[key].as_str().map_or_else(|| if opts[key].is_null() { usual.into() } else { opts[key].to_string() }, String::from);
    let deck = menu("Deck", &before("deck", "questions"), DECKS.iter().map(|(k, name)| ((*k).into(), format!("{name} ({})", count(k)))));
    let phases = std::iter::once(("all".into(), "All phases".into())).chain((0..=5).map(|n| (n.to_string(), format!("Phase {n}"))));
    let phase = menu("Phase", &before("phase", "all"), phases);
    // several vaults: cards from all of them, or just one
    let every = std::iter::once(("all".into(), "Every vault".into())).chain(vaults.iter().map(|v| (text(v, "path").into(), text(v, "name").into())));
    let vault = menu("Vault", &before("vault", "all"), every);
    vault.set_hidden(vaults.len() < 2);
    let (counts, stage) = (span("muted", ""), div("card-stage"));
    tab.add(div("page revise").kid((div("toolbar").kid((&deck, &phase, &vault, &counts)), &stage)));
    let menus = [deck.clone(), phase.clone(), vault.clone()];
    let state = Rc::new(RefCell::new(Revise { data, boxes, vaults: vaults.len(), deck, phase, vault, counts, stage, queue: VecDeque::new(), card: None, shown: false }));
    for m in menus {
        let state = state.clone();
        m.on("change", move |_: Event| deal(&state));
    }
    let s = state.clone();
    tab.set_tab_index(-1);
    tab.on("keydown", move |e: KeyboardEvent| key(&s, &e));
    deal(&state);
}

fn key(state: &Shared, e: &KeyboardEvent) {
    use wasm_bindgen::JsCast;
    let in_menu = e.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|t| t.closest("select").ok().flatten().is_some());
    if in_menu || state.borrow().card.is_none() {
        return;
    }
    let shown = state.borrow().shown;
    match e.key().as_str() {
        " " if !shown => {
            e.prevent_default();
            show(state);
        }
        k @ ("1" | "2" | "3") if shown => {
            e.prevent_default();
            rate(state, k.as_bytes()[0] - b'1');
        }
        _ => {}
    }
}

/// The cards that are due, for what's chosen above
fn deal(state: &Shared) {
    {
        let mut s = state.borrow_mut();
        let (deck, phase, vault) = (chosen(&s.deck), chosen(&s.phase), chosen(&s.vault));
        app::remember("revise.opts", &json!({ "deck": deck, "phase": phase, "vault": vault }));
        let right_phase = |c: &Value| phase == "all" || c["phase"].as_f64().is_some_and(|p| phase.parse() == Ok(p)) || (c["phase"].is_null() && deck == "reference");
        let all: Vec<Value> = s.data[&deck]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| (vault == "all" || c["vault"] == *vault) && right_phase(c))
            .map(|c| {
                let mut c = c.clone();
                c["id"] = card_id(&deck, text(&c, "note"), text(&c, "q")).into();
                c
            })
            .collect();
        let place = |c: &Value| s.boxes[text(c, "id")]["box"].as_f64();
        let learned = all.iter().filter(|c| place(c) >= Some(3.0)).count();
        // never-seen and low boxes first, shuffled within a box
        let due = |c: &&Value| s.boxes[text(c, "id")]["due"].as_f64().is_none_or(|d| d <= Date::now());
        let mut queue: Vec<(f64, Value)> = all.iter().filter(due).map(|c| (place(c).unwrap_or(-1.0) + Math::random(), c.clone())).collect();
        queue.sort_by(|a, b| a.0.total_cmp(&b.0));
        s.queue = queue.into_iter().map(|c| c.1).collect();
        s.counts.set_text_content(Some(&format!("{} due · {learned}/{} learned", s.queue.len(), all.len())));
    }
    next(state);
}

fn next(state: &Shared) {
    let mut s = state.borrow_mut();
    s.card = s.queue.pop_front();
    s.shown = false;
    s.stage.clear();
    let Some(card) = &s.card else {
        let none = chosen(&s.deck) == "mistakes" && s.data["mistakes"].as_array().is_none_or(Vec::is_empty);
        s.stage.add(if none {
            div("card done").kid((el("h2").kid("No mistakes yet."), p("When the compiler or a sanitizer catches something in your code, a card about it lands here, so the ones you meet most come back most.")))
        } else {
            div("card done").kid((
                el("h2").kid("Nothing due."),
                p("Every card in this deck is scheduled for later. Pick another deck or phase, or come back tomorrow."),
                p("\"Do. Or do not. There is no try.\" You did. The 60 tests would be proud.").class("muted"),
            ))
        });
        return;
    };
    let back = div("card-back md").html(&app::markdown(text(card, "a")));
    while let Some(tools) = back.find(".codeblock .code-tools") {
        tools.remove();
    }
    back.set_hidden(true);
    let front = div("card-front md").html(&format!("<p>{}</p>", app::markdown_line(text(card, "q"))));
    let me = state.clone();
    let reveal = button("btn primary card-show", "Show answer (Space)").click(move || show(&me));
    let grade = div("card-grade").kid(
        [("btn", "Again (1)"), ("btn", "Hard (2)"), ("btn primary", "Got it (3)")]
            .iter()
            .zip(0u8..)
            .map(|((class, label), g)| {
                let me = state.clone();
                button(class, label).attr("data-g", &g.to_string()).click(move || rate(&me, g))
            })
            .collect::<Vec<_>>(),
    );
    grade.set_hidden(true);
    let (note, vault) = (text(card, "note").to_string(), card["vault"].as_str().map(String::from));
    let from = if s.vaults > 1 && vault.is_some() { format!("{} › ", text(card, "vaultName")) } else { String::new() };
    let phase = if card["phase"].is_null() { String::new() } else { format!(" · Phase {}", card["phase"]) };
    let source = link_to(&format!("{from}{note}{phase}"), move || app::open_guide(&note, vault.as_deref())).class("muted");
    s.stage.add(div("card").kid((div("card-src").kid(source), front, back, div("card-actions").kid((&reveal, grade)))));
    let _ = reveal.focus();
}

fn show(state: &Shared) {
    let mut s = state.borrow_mut();
    s.shown = true;
    for (part, hidden) in [(".card-back", false), (".card-show", true), (".card-grade", false)] {
        if let Some(e) = s.stage.find(part) {
            e.set_hidden(hidden);
        }
    }
    if let Some(got_it) = s.stage.find("[data-g=\"2\"]") {
        let _ = got_it.focus();
    }
}

fn rate(state: &Shared, grade: u8) {
    {
        let mut s = state.borrow_mut();
        let Some(card) = s.card.take() else { return };
        let id = text(&card, "id").to_string();
        let to = moved(s.boxes[&id]["box"].as_u64().unwrap_or(0), grade);
        s.boxes[&id] = json!({ "box": to, "due": Date::now() + DAYS[to as usize] * 24.0 * HOUR - HOUR });
        if grade == 0 {
            // see it again soon
            let at = s.queue.len().min(3);
            s.queue.insert(at, card);
        }
        app::remember("revise.boxes", &s.boxes);
    }
    next(state);
}

pub fn init() {
    app::command("revise.open", "Revise (flashcards)", &["Ctrl+Shift+V"], false, || async {
        let here: Rc<RefCell<Option<El>>> = Rc::default();
        let mine = here.clone();
        let draw = move |tab: El| {
            mine.replace(Some(tab.clone()));
            spawn_local(fill(tab));
        };
        app::open_tab(Tab { id: "revise", kind: "revise", title: "Revise", again: Some("revise.open") }, draw, move || {
            if let Some(tab) = &*here.borrow() {
                let _ = tab.focus();
            }
        });
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_keep_their_names() {
        // from the JavaScript this used to be
        assert_eq!(card_id("questions", "1.01 Pointers", "What does *p mean?"), "q1m82106");
        assert_eq!(card_id("why", "é😀", "ü"), "w1m0uh4w");
        assert_eq!(card_id("reference", "", ""), "r1jqarez");
    }

    #[test]
    fn boxes() {
        assert_eq!([moved(3, 0), moved(0, 1), moved(3, 1), moved(3, 2), moved(5, 2)], [0, 1, 3, 4, 5]);
    }
}
