//! Learn Russian (Learn → Russian): the alphabet, words with spaced
//! repetition, and typing in Cyrillic. Goes with the Russian-Path vault (the
//! grammar, a note at a time; its questions are Revise flashcards).
//!
//!   Alphabet   a letter, pick its sound (or a sound, pick its letter)
//!   Words      Russian to English first; once you know a word, English to
//!              Russian, typed. Leitner boxes: a word you get right comes
//!              back after 1, 2, 4, 8, 16 days; a miss brings it back today
//!   Type it    copy Russian words to learn the keyboard
//!
//! Typing Cyrillic needs no Russian keyboard: with "phonetic typing" on,
//! Latin letters turn into Russian ones as you type (privet → привет). With
//! a Russian keyboard layout in Windows or Linux, just type.
//! 🔊 says it aloud when the system has a Russian voice.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Date, Math};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, HtmlInputElement, HtmlSelectElement, KeyboardEvent, SpeechSynthesis, SpeechSynthesisUtterance, SpeechSynthesisVoice};

use crate::app::{self, Tab};
use crate::dom::{El, button, callback, choices, div, el, p, select, span, window};
use crate::russian_data::{ALPHABET, Letter, TO_CYRILLIC, WORDS, Word};

// ---- letters

/// Latin letters -> Cyrillic, keeping capitals and anything already Cyrillic
fn to_cyrillic(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(first) = rest.chars().next() {
        let starts = |latin: &str| rest.get(..latin.len()).is_some_and(|s| s.eq_ignore_ascii_case(latin));
        let Some((latin, cyrillic)) = TO_CYRILLIC.iter().find(|(latin, _)| starts(latin)) else {
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        };
        if first.is_uppercase() { out += &capital(cyrillic) } else { out += cyrillic }
        rest = &rest[latin.len()..];
    }
    out
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().into_iter().flat_map(char::to_uppercase).chain(c).collect()
}

/// Cyrillic -> Latin letters, to read along while the alphabet is new
fn to_latin(text: &str) -> String {
    let mut out = String::new();
    for ch in no_stress(text).chars() {
        let low = ch.to_lowercase().next().unwrap_or(ch);
        let latin = match low {
            'а' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'д' => "d", 'е' | 'э' => "e", 'ё' => "yo", 'ж' => "zh", 'з' => "z", 'и' => "i", 'й' | 'ы' => "y",
            'к' => "k", 'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o", 'п' => "p", 'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "kh",
            'ц' => "ts", 'ч' => "ch", 'ш' => "sh", 'щ' => "shch", 'ъ' => "", 'ь' => "'", 'ю' => "yu", 'я' => "ya",
            _ => {
                out.push(ch);
                continue;
            }
        };
        if ch == low { out += latin } else { out += &capital(latin) }
    }
    out
}

fn no_stress(s: &str) -> String {
    s.replace('\u{301}', "")
}

/// Stress marks, capitals, spaces and full stops don't matter; ё counts as е
fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| no_stress(s).to_lowercase().replace('ё', "е").replace(['.', ',', '!', '?', '…'], "").split_whitespace().collect::<Vec<_>>().join(" ");
    plain(a) == plain(b)
}

/// While you type: what's certain turns Cyrillic, and the end waits when a
/// longer sound may still be coming (s → sh → shch)
fn as_you_type(before: &str) -> String {
    let waits = ["shc", "sh", "s", "y", "z", "k", "t", "c", "e"].iter().find(|w| before.get(before.len().wrapping_sub(w.len())..).is_some_and(|end| end.eq_ignore_ascii_case(w)));
    let (head, end) = before.split_at(before.len() - waits.map_or(0, |w| w.len()));
    to_cyrillic(head) + end
}

// ---- speech

fn speech() -> Option<SpeechSynthesis> {
    // without it, asking for it is an error
    app::get(&window(), "speechSynthesis").is_truthy().then(|| window().speech_synthesis().ok()).flatten()
}

fn voice() -> Option<SpeechSynthesisVoice> {
    speech()?.get_voices().iter().map(JsCast::unchecked_into::<SpeechSynthesisVoice>).find(|v| {
        let lang = v.lang().to_lowercase();
        lang == "ru" || lang.starts_with("ru-") || lang.starts_with("ru_")
    })
}

fn say(text: &str) {
    if let (Some(s), Some(v), Ok(u)) = (speech(), voice(), SpeechSynthesisUtterance::new_with_text(&no_stress(text).replace('…', ""))) {
        u.set_lang(&v.lang());
        u.set_voice(Some(&v));
        u.set_rate(0.85);
        s.cancel();
        s.speak(&u);
    }
}

fn say_button(text: &'static str) -> Option<El> {
    voice().map(|_| button("btn small ru-say", "🔊").tip("Say it").click(move || say(text)))
}

// ---- what you know

const DAYS: [f64; 7] = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

/// How well: 1 after a miss, one more each time you're right
fn box_of(table: &Value, key: &str) -> u64 {
    table[key]["box"].as_u64().unwrap_or(0)
}

fn mark(table: &mut Value, key: &str, right: bool, now: f64) {
    let c = &table[key];
    let seen = c["seen"].as_u64().unwrap_or(0) + 1;
    let place = if right { (box_of(table, key) + 1).min(DAYS.len() as u64 - 1) } else { 1 };
    let due = now + if right { DAYS[place as usize] * 86_400_000.0 } else { 0.0 };
    table[key] = json!({ "box": place, "due": due, "seen": seen });
}

fn shuffle<T>(mut list: Vec<T>) -> Vec<T> {
    for i in (1..list.len()).rev() {
        list.swap(i, (Math::random() * (i + 1) as f64) as usize);
    }
    list
}

// ---- the page

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Alphabet,
    Words,
    Type,
}

#[derive(Clone)]
enum Card {
    None,
    Letter { letter: &'static Letter, forward: bool, options: Vec<&'static Letter>, answer: Option<&'static Letter> },
    /// Russian to English: pick one
    Meaning { word: &'static Word, options: Vec<&'static Word>, answer: Option<&'static Word> },
    /// English to Russian: typed. Or just copied, to learn the keys
    Typed { word: &'static Word, copy: bool, answer: Option<String> },
}

struct Trainer {
    page: El,
    progress: Value,
    mode: Mode,
    topic: String,
    phonetic: bool,
    card: Card,
}
type Shared = Rc<RefCell<Trainer>>;

pub fn init() {
    app::command("learn.russian", "Learn Russian: the alphabet, words, typing", &[], false, || async {
        app::open_tab(Tab { id: "russian", kind: "russian", title: "Russian", again: Some("learn.russian") }, |tab| spawn_local(fill(tab)), || {});
        Ok(())
    });
}

async fn fill(tab: El) {
    let mut progress = app::remembered("russian.progress", json!({})).await;
    for table in ["letters", "words"] {
        if !progress[table].is_object() {
            progress[table] = json!({});
        }
    }
    let page = div("page russian");
    tab.add(&page);
    let state = Rc::new(RefCell::new(Trainer { page, progress, mode: Mode::Alphabet, topic: "All".into(), phonetic: true, card: Card::None }));
    // the browser finds its voices in its own time
    if let Some(s) = speech().filter(|_| voice().is_none()) {
        let state = state.clone();
        s.set_onvoiceschanged(Some(&callback(move |_: JsValue| {
            if voice().is_some() {
                draw(&state);
            }
        })));
    }
    draw(&state);
}

/// Changes something, writes your progress down, and draws it again
fn answered(state: &Shared, aloud: &str, f: impl FnOnce(&mut Trainer)) {
    f(&mut state.borrow_mut());
    app::remember("russian.progress", &state.borrow().progress);
    if !aloud.is_empty() {
        say(aloud);
    }
    draw(state);
}

fn draw(state: &Shared) {
    if matches!(state.borrow().card, Card::None) {
        let card = next_card(&state.borrow());
        state.borrow_mut().card = card;
    }
    let t = state.borrow();
    t.page.clear();
    t.page.add(header(state, &t));
    if voice().is_none() {
        t.page.add(p("No Russian voice for 🔊 on this computer. On Windows: Settings → Time & language → Speech → Add voices → Russian. On Linux: install speech-dispatcher with espeak-ng (sudo apt install espeak-ng speech-dispatcher-espeak-ng).").class("muted small"));
    }
    if t.mode == Mode::Words {
        t.page.add(topics(state, &t));
    }
    match &t.card {
        Card::Letter { letter, forward, options, answer } => t.page.add((letter_card(state, letter, *forward, options, *answer), alphabet_table(&t))),
        Card::Meaning { word, options, answer } => t.page.add(meaning_card(state, word, options, *answer)),
        Card::Typed { word, copy, answer } => t.page.add(typed_card(state, &t, word, *copy, answer.as_deref())),
        Card::None => t.page.add(div("ru-card").kid(p("Nothing due in this topic. Come back tomorrow, or pick another topic."))),
    }
    if let Some(next) = t.page.find(".ru-reveal .btn.primary") {
        next.focus_soon();
    }
}

fn next_button(state: &Shared) -> El {
    let state = state.clone();
    button("btn primary", "Next").click(move || {
        state.borrow_mut().card = Card::None;
        draw(&state);
    })
}

fn header(state: &Shared, t: &Trainer) -> El {
    let state = state.clone();
    let modes = choices("What to practise", &[(Mode::Alphabet, "Alphabet"), (Mode::Words, "Words"), (Mode::Type, "Type it")], &t.mode, move |mode| {
        {
            let mut t = state.borrow_mut();
            (t.mode, t.card) = (mode, Card::None);
        }
        draw(&state);
    });
    let letters = ALPHABET.iter().filter(|a| box_of(&t.progress["letters"], a.0) >= 2).count();
    let words = WORDS.iter().filter(|w| known(t, w)).count();
    div("ru-head").kid((
        el("h1").kid(("Русский", span("muted small", " · Russian"))),
        modes,
        span("muted small", &format!("{letters}/{} letters · {words}/{} words known", ALPHABET.len(), WORDS.len())),
        div("grow"),
        button("btn small", "The course notes").tip("The grammar, a note at a time (the Russian-Path vault)").click(|| app::open_guide("Russian Start Here", None)),
    ))
}

fn known(t: &Trainer, w: &Word) -> bool {
    box_of(&t.progress["words"], &format!("{}|ru", w.0)) >= 2
}

fn next_card(t: &Trainer) -> Card {
    match t.mode {
        Mode::Alphabet => {
            // the least known first; a little chance, so it isn't always in order
            let Some((_, letter)) = ALPHABET.iter().map(|a| (box_of(&t.progress["letters"], a.0) as f64 + Math::random() * 1.5, a)).min_by(|a, b| a.0.total_cmp(&b.0)) else { return Card::None };
            let mut options: Vec<_> = shuffle(ALPHABET.iter().filter(|a| a.0 != letter.0).collect()).into_iter().take(3).collect();
            options.push(letter);
            Card::Letter { letter, forward: Math::random() < 0.6, options: shuffle(options), answer: None }
        }
        Mode::Type => Card::Typed { word: &WORDS[(Math::random() * WORDS.len() as f64) as usize % WORDS.len()], copy: true, answer: None },
        Mode::Words => {
            let table = &t.progress["words"];
            let mut cards: Vec<(&Word, bool, &Value)> = vec![];
            for w in WORDS.iter().filter(|w| t.topic == "All" || w.2 == t.topic) {
                cards.push((w, true, &table[format!("{}|ru", w.0)]));
                if known(t, w) {
                    cards.push((w, false, &table[format!("{}|en", w.0)]));
                }
            }
            let now = Date::now();
            let number = |c: &Value, k: &str| c[k].as_f64().unwrap_or(0.0);
            let mut due: Vec<_> = cards.iter().filter(|c| !c.2.is_null() && number(c.2, "due") <= now).collect();
            due.sort_by(|a, b| number(a.2, "box").total_cmp(&number(b.2, "box")).then(number(a.2, "due").total_cmp(&number(b.2, "due"))));
            let pick = (Math::random() * due.len().min(3) as f64) as usize;
            let Some(&&(word, meaning, _)) = due.get(pick).or(cards.iter().find(|c| c.2.is_null()).as_ref()) else { return Card::None };
            if !meaning {
                return Card::Typed { word, copy: false, answer: None };
            }
            // the wrong answers come from the same topic if they can
            let mut others = shuffle(WORDS.iter().filter(|x| x.0 != word.0 && x.1 != word.1).collect());
            others.sort_by_key(|x| x.2 != word.2);
            others.truncate(3);
            others.push(word);
            Card::Meaning { word, options: shuffle(others), answer: None }
        }
    }
}

fn option(label: &str, letter: bool, answered: bool, right: bool, chosen: bool) -> El {
    let class = format!("btn ru-option{}{}", if letter { " ru-letter" } else { "" }, if answered && right { " right" } else if chosen { " wrong" } else { "" });
    button(&class, label).off(answered)
}

fn letter_card(state: &Shared, a: &'static Letter, forward: bool, options: &[&'static Letter], answer: Option<&'static Letter>) -> El {
    let list = div("ru-options");
    for &o in options {
        let (state, right) = (state.clone(), o.0 == a.0);
        list.add(option(if forward { o.2 } else { o.0 }, !forward, answer.is_some(), right, answer.is_some_and(|x| x.0 == o.0)).click(move || {
            answered(&state, a.3, |t| {
                if let Card::Letter { answer, .. } = &mut t.card {
                    *answer = Some(o);
                }
                mark(&mut t.progress["letters"], a.0, right, Date::now());
            });
        }));
    }
    div("ru-card").kid((
        div("muted small").kid(if forward { "Which sound is this letter?" } else { "Which letter makes this sound?" }),
        div(if forward { "ru-big" } else { "ru-sound" }).kid(if forward { a.0 } else { a.2 }),
        list,
        answer.map(|_| {
            div("ru-reveal").kid((
                el("p").kid((span("ru-mid", a.0), format!(" is {}. ", a.2), span("ru-mid", a.3), format!(" ({}) means \"{}\". ", to_latin(a.3), a.4), say_button(a.3))),
                (!a.5.is_empty()).then(|| p(a.5).class("muted")),
                next_button(state),
            ))
        }),
    ))
}

fn alphabet_table(t: &Trainer) -> El {
    let table = el("table");
    for a in ALPHABET {
        let known = box_of(&t.progress["letters"], a.0) >= 2;
        table.add(el("tr").class(if known { "known" } else { "" }).kid((
            el("td").class("ru-mid").kid(a.0),
            el("td").kid(a.2),
            el("td").kid((a.3, " ", span("muted small", &format!("{}, {}", to_latin(a.3), a.4)))),
            el("td").class("muted small").kid(a.5),
        )));
    }
    el("details").class("ru-table").kid((el("summary").kid("The whole alphabet"), table))
}

fn topics(state: &Shared, t: &Trainer) -> El {
    let mut all = vec!["All"];
    for w in WORDS {
        if !all.contains(&w.2) {
            all.push(w.2);
        }
    }
    let menu = select(&all, &t.topic, "Topic");
    let (state, me) = (state.clone(), menu.clone());
    let menu = menu.on("change", move |_: Event| {
        {
            let mut t = state.borrow_mut();
            (t.topic, t.card) = (me.is::<HtmlSelectElement>().value(), Card::None);
        }
        draw(&state);
    });
    div("row").kid((span("muted small", "Topic"), menu, span("muted small", "New words come in order; ones you know come back after 1, 2, 4, 8, 16 days; a miss comes back today.")))
}

fn meaning_card(state: &Shared, w: &'static Word, options: &[&'static Word], answer: Option<&'static Word>) -> El {
    let list = div("ru-options");
    for &o in options {
        let (state, right) = (state.clone(), o.0 == w.0);
        list.add(option(o.1, false, answer.is_some(), right, answer.is_some_and(|x| x.0 == o.0)).click(move || {
            answered(&state, w.0, |t| {
                if let Card::Meaning { answer, .. } = &mut t.card {
                    *answer = Some(o);
                }
                mark(&mut t.progress["words"], &format!("{}|ru", w.0), right, Date::now());
            });
        }));
    }
    div("ru-card").kid((
        div("muted small").kid(format!("What does it mean? ({})", w.2)),
        div("ru-word").kid((w.0, " ", say_button(w.0))),
        el("details").class("ru-hint").kid((el("summary").class("small").kid("Show it in Latin letters"), span("", &to_latin(w.0)))),
        list,
        answer.map(|x| reveal(state, w, x.0 == w.0, None)),
    ))
}

fn reveal(state: &Shared, w: &'static Word, right: bool, typed: Option<&str>) -> El {
    div(if right { "ru-reveal ok" } else { "ru-reveal" }).kid((
        el("p").kid((if right { "✓ " } else { "✗ " }, span("ru-mid", w.0), format!(" ({}) = {} ", to_latin(w.0), w.1), say_button(w.0))),
        typed.filter(|_| !right).map(|t| p(&format!("You typed {}. Stress marks and ё/е don't matter; spelling does.", if t.is_empty() { "(nothing)" } else { t })).class("muted")),
        next_button(state),
    ))
}

fn typed_card(state: &Shared, t: &Trainer, w: &'static Word, copy: bool, answer: Option<&str>) -> El {
    let back = state.clone();
    let input = russian_input(state, t, answer.unwrap_or(""), move |typed| {
        let right = same(&typed, w.0);
        answered(&back, if copy { "" } else { w.0 }, |t| {
            if let Card::Typed { answer, .. } = &mut t.card {
                *answer = Some(typed);
            }
            if !copy {
                mark(&mut t.progress["words"], &format!("{}|en", w.0), right, Date::now());
            } else if right {
                t.progress["typed"] = json!(t.progress["typed"].as_u64().unwrap_or(0) + 1);
            }
        });
    });
    let question = if copy {
        (div("muted small").kid(format!("Type it in Cyrillic ({})", w.1)), div("ru-word").kid((w.0, " ", say_button(w.0))))
    } else {
        (div("muted small").kid(format!("In Russian? ({})", w.2)), div("ru-sound").kid(w.1))
    };
    let after = answer.map(|typed| {
        let right = same(typed, w.0);
        if !copy {
            return reveal(state, w, right, Some(typed));
        }
        let said = if right {
            format!("✓ {} typed right so far.", t.progress["typed"].as_u64().unwrap_or(0))
        } else {
            format!("✗ You typed {}; it's {}.", if typed.is_empty() { "(nothing)" } else { typed }, no_stress(w.0))
        };
        div(if right { "ru-reveal ok" } else { "ru-reveal" }).kid((p(&said), next_button(state)))
    });
    div("ru-card").kid((question, input, after))
}

/// A text box that turns Latin letters into Cyrillic as you type (if on)
fn russian_input(state: &Shared, t: &Trainer, value: &str, submit: impl Fn(String) + Clone + 'static) -> El {
    let hint = |phonetic| if phonetic { "Type with Latin letters: privet → привет" } else { "Type in Russian" };
    let field = el("input").class("field ru-input").attr("type", "text").attr("value", value).attr("spellcheck", "false").attr("autocomplete", "off").attr("placeholder", hint(t.phonetic));
    let input: HtmlInputElement = field.is();
    let (s, i) = (state.clone(), input.clone());
    let field = field.on("input", move |_: Event| {
        if !s.borrow().phonetic {
            return;
        }
        // where the cursor is, as the browser counts
        let units: Vec<u16> = i.value().encode_utf16().collect();
        let at = i.selection_start().ok().flatten().map_or(units.len(), |n| (n as usize).min(units.len()));
        let head = as_you_type(&String::from_utf16_lossy(&units[..at]));
        i.set_value(&format!("{head}{}", String::from_utf16_lossy(&units[at..])));
        let end = head.encode_utf16().count() as u32;
        let _ = i.set_selection_range(end, end);
    });
    let (s, i) = (state.clone(), input.clone());
    let done = move || {
        let typed = i.value();
        let phonetic = s.borrow().phonetic;
        submit(if phonetic { to_cyrillic(&typed) } else { typed });
    };
    let enter = done.clone();
    let field = field.on("keydown", move |e: KeyboardEvent| {
        if e.key() == "Enter" {
            enter();
        }
    });
    let tick = el("input").attr("type", "checkbox");
    tick.is::<HtmlInputElement>().set_checked(t.phonetic);
    let (s, i, me) = (state.clone(), input, tick.clone());
    let tick = tick.on("change", move |_: Event| {
        let on = me.is::<HtmlInputElement>().checked();
        s.borrow_mut().phonetic = on;
        i.set_placeholder(hint(on));
        let _ = i.focus();
    });
    field.focus_soon();
    div("ru-typing").kid((
        field,
        div("row").kid((
            button("btn primary", "Check").click(done),
            el("label").class("check small").kid((tick, " phonetic typing")),
            el("details").class("small").kid((
                el("summary").kid("Which keys?"),
                p("a б=b в=v г=g д=d е=e (ye) ё=yo ж=zh з=z и=i й=j к=k л=l м=m н=n о=o п=p р=r с=s т=t у=u ф=f х=kh (or h) ц=ts (or c) ч=ch ш=sh щ=shch (or w) ъ=# ы=y ь=' э=eh ю=yu я=ya (or q)").class("muted"),
            )),
        )),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_both_ways() {
        for (latin, russian) in [("privet", "привет"), ("Privet", "Привет"), ("shchi", "щи"), ("ya", "я"), ("Yozh!", "Ёж!"), ("да", "да"), ("den'", "день")] {
            assert_eq!(to_cyrillic(latin), russian);
        }
        for (russian, latin) in [("приве\u{301}т", "privet"), ("Щи", "Shchi"), ("объём", "obyom"), ("C++ это", "C++ eto")] {
            assert_eq!(to_latin(russian), latin);
        }
    }

    #[test]
    fn typing_waits_for_the_rest_of_a_sound() {
        assert_eq!(["p", "s", "sh", "shc", "shch", "привеt", "é"].map(as_you_type), ["п", "s", "sh", "shc", "щ", "привеt", "é"]);
    }

    #[test]
    fn answers() {
        assert!(same("  Елка ", "ёлка") && same("пое\u{301}хали!", "поехали") && !same("дом", "том"));
        assert!(!same("мат", "мать"));
        assert_eq!(to_cyrillic("Privet, kak dela? shchi yolka"), "Привет, как дела? щи ёлка");
        assert_eq!(to_latin("Здра\u{301}вствуйте"), "Zdravstvuyte");
        assert!(ALPHABET.len() == 33 && WORDS.len() >= 200);
        // the stress is always on a vowel
        assert!(WORDS.iter().flat_map(|w| w.0.split('\u{301}').rev().skip(1)).all(|before| before.ends_with(|c| "аеёиоуыэюяАЕЁИОУЫЭЮЯ".contains(c))));
        // every word can be typed the way the trainer spells it
        assert!(WORDS.iter().all(|w| same(&to_cyrillic(&no_stress(w.0)), w.0)));
    }

    #[test]
    fn boxes() {
        let mut t = json!({});
        mark(&mut t, "a", true, 0.0);
        mark(&mut t, "a", true, 0.0);
        assert_eq!(t["a"], json!({ "box": 2, "due": 2.0 * 86_400_000.0, "seen": 2 }));
        mark(&mut t, "a", false, 5.0);
        assert_eq!(t["a"], json!({ "box": 1, "due": 5.0, "seen": 3 }));
    }
}
