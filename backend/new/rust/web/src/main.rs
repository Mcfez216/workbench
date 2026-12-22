//! @PACKAGE@: a small web server with nothing but the standard library. Run it
//! (Ctrl+F9) and open http://localhost:8080 in a browser. Ctrl+C stops it.
//! Each connection gets its own thread. (For a real one, the axum crate.)
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

fn respond(mut stream: TcpStream, visits: &AtomicUsize) -> std::io::Result<()> {
    let mut first = String::new();
    BufReader::new(&stream).read_line(&mut first)?;
    // "GET /path HTTP/1.1"
    let path = first.split_whitespace().nth(1).unwrap_or("/");
    let (status, kind, body) = match path {
        "/" => {
            let n = visits.fetch_add(1, Ordering::Relaxed) + 1;
            ("200 OK", "text/html", format!("<h1>Hello from Rust</h1><p>Visit number {n}.</p><p>Try <a href=\"/hello/Ada\">/hello/Ada</a>.</p>"))
        }
        p if p.starts_with("/hello/") => {
            let name: String = p["/hello/".len()..].chars().filter(|c| c.is_alphanumeric()).take(40).collect();
            ("200 OK", "text/plain", format!("Hello, {name}!\n"))
        }
        _ => ("404 Not Found", "text/plain", "Nothing here.\n".to_string()),
    };
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:8080")?;
    println!("Listening on http://localhost:8080 (Ctrl+C stops it)");
    let visits = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let stream = stream?;
        let visits = Arc::clone(&visits);
        thread::spawn(move || {
            if let Err(e) = respond(stream, &visits) {
                eprintln!("@PACKAGE@: {e}");
            }
        });
    }
    Ok(())
}
