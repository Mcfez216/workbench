//! Music: YouTube Music in a window of its own, so it keeps playing while you
//! work. The app's window (window/) opens it, with its own cookies and no way
//! to reach the app; in a browser it's a normal tab.
//!
//! Under WSL, sound from the app's own window crackles (it goes through
//! WSLg's remote-desktop audio): there Music opens in its own Windows window,
//! an Edge "app" window with no tabs or address bar, playing through Windows'
//! own audio. Settings → Music can keep it in Linux.

use std::cell::RefCell;

use serde_json::json;

use crate::app::{self, Status};
use crate::desktop::{answer_to, in_window, tell};
use crate::dom::window;

struct Settings {
    url: String,
    place: String,
    wsl: bool,
}
thread_local!(static SET: RefCell<Settings> = RefCell::new(Settings { url: "https://music.youtube.com/".into(), place: "auto".into(), wsl: false }));

pub fn set(url: Option<String>, place: Option<String>, wsl: bool) {
    SET.with_borrow_mut(|s| {
        if let Some(url) = url.filter(|u| ["https://music.youtube.com/", "https://www.youtube.com/"].iter().any(|ok| u.starts_with(ok))) {
            s.url = url;
        }
        s.place = place.filter(|p| !p.is_empty()).unwrap_or_else(|| "auto".into());
        s.wsl = wsl;
    });
}

async fn in_windows(url: &str) -> bool {
    match app::call("music.windows", json!({ "url": url })).await {
        Ok(_) => {
            app::status("music", "♪ in its own window", Status { order: 70, title: "YouTube Music is playing in its own Windows window (Settings → Music)", ..Default::default() });
            app::toast("YouTube Music opened in its own window, playing through Windows (no crackle). Your media keys work there.", "ok", 7000);
            true
        }
        Err(e) => {
            app::toast(&format!("{e}. Playing from Linux instead."), "info", 7000);
            false
        }
    }
}

async fn open(inside: bool) -> Result<(), String> {
    let (url, elsewhere) = SET.with_borrow(|s| (s.url.clone(), s.wsl && s.place != "app"));
    if !in_window() {
        let _ = window().open_with_url_and_target_and_features(&url, "_blank", "noopener");
        app::toast("Opened YouTube Music in your browser.", "info", 6000);
    } else if inside || !elsewhere || !in_windows(&url).await {
        tell(json!({ "do": "music", "url": url })); // opens it, or brings it to the front
    }
    Ok(())
}

/// The song, from the music window's title
fn playing(title: &str) -> &str {
    let t = title.trim_end();
    t.strip_suffix("YouTube Music").map_or(t, |t| t.trim_end().trim_end_matches(['-', '|'])).trim()
}

pub fn init() {
    if in_window() {
        // or null, when you close it
        answer_to("mhdeMusic", |title| {
            let title = title.as_string().unwrap_or_default();
            let song = playing(&title);
            let text = if song.is_empty() { String::new() } else { format!("♪ {}", song.chars().take(40).collect::<String>()) };
            app::status("music", &text, Status { order: 70, title: song, click: Some("music.open"), ..Default::default() });
        });
    }
    app::command("music.open", "Music", &[], false, || open(false));
    app::command("music.inside", "Music: play from Linux (WSL)", &[], false, || open(true));
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_playing() {
        for (title, song) in [("Blue Monday - YouTube Music", "Blue Monday"), ("A-ha | YouTube Music ", "A-ha"), ("YouTube Music", ""), ("", ""), ("Song", "Song")] {
            assert_eq!(super::playing(title), song);
        }
    }
}
