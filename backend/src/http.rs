//! The page and the WebSocket, behind three locks. This server can run a
//! shell, so a web page open in your browser must never be able to use it:
//!
//! 1. a random 256-bit token, given to the app's window once in its address,
//!    then kept in an HttpOnly, SameSite=Strict cookie;
//! 2. every request needs that cookie, the WebSocket's too;
//! 3. the WebSocket must also come from this server's own page (`Origin`).

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};

use crate::rpc::{self, App, Window};

struct Site {
    app: Arc<App>,
    web: PathBuf,
    origin: String,
    token: String,
}

pub fn router(app: Arc<App>, web: PathBuf, origin: String, token: String) -> Router {
    let site = Arc::new(Site { app, web, origin, token });
    Router::new()
        .route("/ws", any(socket))
        .fallback(get(page))
        // around both: nothing gets past without the token
        .layer(middleware::from_fn_with_state(site.clone(), locked))
        .with_state(site)
}

pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compare without stopping at the first difference, which would let someone
/// guess the token one letter at a time by how long the answer takes
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn url_token(uri: &Uri) -> Option<&str> {
    uri.query()?.split('&').find_map(|q| q.strip_prefix("t="))
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::COOKIE)?.to_str().ok()?.split(';').find_map(|c| c.trim().strip_prefix("cpw="))
}

/// The first visit trades the token in the address for a cookie; the page
/// then takes it out of the address
async fn locked(State(site): State<Arc<Site>>, req: Request, next: Next) -> Response {
    let from_url = url_token(req.uri());
    let shown = from_url.or_else(|| cookie(req.headers()));
    if !shown.is_some_and(|t| same(t, &site.token)) {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    let first_visit = from_url.is_some();
    let mut res = next.run(req).await;
    if first_visit && res.status().is_success() {
        let value = format!("cpw={}; HttpOnly; SameSite=Strict; Path=/", site.token);
        res.headers_mut().insert(header::SET_COOKIE, value.parse().expect("hex digits"));
    }
    res
}

/// web/<path>, or None for anything that would leave that folder
fn inside(web: &Path, url_path: &str) -> Option<PathBuf> {
    let rel = match url_path.trim_start_matches('/') {
        "" => "index.html",
        rel => rel,
    };
    // The app's own files have plain names, so an address with % in it (or a
    // Windows \ or C:) is never one of them
    if rel.contains(['%', '\\', ':']) || !Path::new(rel).components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(web.join(rel))
}

async fn page(State(site): State<Arc<Site>>, uri: Uri) -> Response {
    let not_found = || (StatusCode::NOT_FOUND, "Not found").into_response();
    let Some(file) = inside(&site.web, uri.path()) else { return not_found() };
    let Ok(data) = tokio::fs::read(&file).await else { return not_found() };
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let mime = match ext {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "css" => "text/css; charset=utf-8",
        "ttf" => "font/ttf",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "json" | "map" => "application/json",
        _ => "application/octet-stream",
    };
    let headers = [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")];
    let mut res = (headers, data).into_response();
    if ext == "html" {
        let socket = site.origin.replace("http", "ws");
        let policy = format!(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
             font-src 'self' data:; connect-src 'self' {socket}; frame-src 'none'; object-src 'none'; \
             base-uri 'none'; form-action 'none'"
        );
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, policy.parse().expect("plain ASCII"));
    }
    res
}

async fn socket(State(site): State<Arc<Site>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let ours = headers.get(header::ORIGIN).is_some_and(|o| o.as_bytes() == site.origin.as_bytes());
    // The cookie itself, not only a token in the address
    if !ours || !cookie(&headers).is_some_and(|t| same(t, &site.token)) {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    const MAX: usize = 64 * 1024 * 1024;
    ws.max_message_size(MAX).max_frame_size(MAX).on_upgrade(move |s| talk(site.app.clone(), s))
}

/// One window, for as long as it's open
async fn talk(app: Arc<App>, mut socket: WebSocket) {
    let (window, mut outbox) = Window::new();
    let key = app.windows.add(window.clone());
    loop {
        tokio::select! {
            Some(text) = outbox.recv() => {
                if socket.send(Message::Text(Utf8Bytes::from(&*text))).await.is_err() { break }
                window.sent(text.len());
            }
            got = socket.recv() => match got {
                Some(Ok(Message::Text(text))) => rpc::receive(&app, &window, &text),
                Some(Ok(_)) => {}                  // pings are answered for us
                Some(Err(_)) | None => break,      // closed
            },
        }
    }
    app.windows.remove(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_stay_inside_the_web_folder() {
        let web = Path::new("/app/web");
        assert_eq!(inside(web, "/"), Some(web.join("index.html")));
        assert_eq!(inside(web, "/dist/app.js"), Some(web.join("dist/app.js")));
        for bad in ["/../main.js", "/dist/../../main.js", "/%2e%2e/main.js", "/..\\main.js", "/C:/x"] {
            assert_eq!(inside(web, bad), None, "{bad}");
        }
    }

    #[test]
    fn tokens() {
        assert_eq!(new_token().unwrap().len(), 64);
        assert_ne!(new_token().unwrap(), new_token().unwrap());
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab") && !same("", "a"));
    }
}
