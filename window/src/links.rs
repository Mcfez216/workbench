//! Which addresses may open in the app. Any other opens in your browser.

/// Links in the app that lead out of it
pub fn open_outside(url: &str) {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return; // never file: or a program's own scheme
    }
    let _ = open::that_detached(url); // under WSL, your Windows browser
}

/// YouTube's own pages, and what signing in to it goes through
pub fn is_music(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    const PAGES: [&str; 6] = ["music.youtube.com", "www.youtube.com", "m.youtube.com", "consent.youtube.com", "accounts.google.com", "accounts.youtube.com"];
    // google.com, www.google.co.uk: only short names after "google."
    let country = host.strip_prefix("www.").unwrap_or(host).strip_prefix("google.");
    PAGES.contains(&host) || country.is_some_and(|c| c.split('.').count() <= 2 && c.split('.').all(|part| (2..=3).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_lowercase())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_pages() {
        for yes in ["https://music.youtube.com/", "https://music.youtube.com", "https://accounts.google.com/signin?x=1", "https://www.google.co.uk/a", "https://google.com?x"] {
            assert!(is_music(yes), "{yes}");
        }
        for no in ["http://music.youtube.com/", "https://music.youtube.com.evil.example/", "https://music.youtube.com@evil.example/", "https://google.evil.com/", "https://google.com.evil.example/", "https://example.org/https://music.youtube.com/", "file:///etc/passwd", ""] {
            assert!(!is_music(no), "{no}");
        }
    }
}
