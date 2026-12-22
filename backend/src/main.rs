//! MHDE's backend, in Rust.
//!
//! The app's backend is moving here from server/ (Node.js), one group of
//! methods at a time. This program owns everything the window touches: the
//! port, the token, the page and the WebSocket. A message for a method that
//! has moved is answered here ([`rpc`]); any other goes to the Node half, a
//! child process on the other end of a pipe ([`node`]). The window can't tell
//! which half answered.
//!
//! Reading order: `rpc` (messages in and out), `state` (the smallest group of
//! methods), `config`, `files`, `guides`, `git`, `http`, `node`, `parse`,
//! `run`, `build`, `terminal`, `gdb`, `debugger`, `lsp`, `update`. `system` knows how
//! Linux, OpenBSD and Windows differ.

mod about;
mod build;
mod config;
mod debugger;
mod files;
mod gdb;
mod git;
mod guides;
mod http;
mod imap;
mod included;
mod irc;
mod learn;
mod libraries;
mod lsp;
mod mail;
mod memory;
mod net;
mod node;
mod parse;
mod paths;
mod project;
mod roots;
mod rpc;
mod run;
mod secrets;
mod security;
mod state;
mod system;
mod terminal;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;

/// What the command line can say. All of it is optional.
struct Options {
    /// The app's folder: the one with server/ and web/ in it
    root: PathBuf,
    /// The Node.js program that runs the other half
    node: String,
    /// 0: any free port
    port: u16,
    /// Started by the desktop app: say where we are as JSON, and stop when
    /// our stdin closes, so we never outlive it
    child: bool,
}

fn options() -> Result<Options, String> {
    let mut o = Options { root: PathBuf::new(), node: "node".into(), port: 0, child: false };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--root" => o.root = value()?.into(),
            "--node" => o.node = value()?,
            "--port" => o.port = value()?.parse().map_err(|e| format!("--port: {e}"))?,
            "--child" => o.child = true,
            _ => return Err(format!("unknown option {arg}\nusage: mhde-backend [--root DIR] [--node PROGRAM] [--port N] [--child]")),
        }
    }
    if o.root.as_os_str().is_empty() {
        // backend/target/release/mhde-backend: the app is a few folders up
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let found = exe.ancestors().find(|d| d.join("server/bridge.js").is_file());
        o.root = found.ok_or("can't find the app's folder: use --root")?.to_path_buf();
    }
    // absolute, but not canonicalize(): on Windows that gives \\?\C:\..., which Node can't use
    o.root = std::path::absolute(&o.root).map_err(|e| e.to_string())?;
    Ok(o)
}

#[tokio::main]
async fn main() -> ExitCode {
    // `mhde-backend --parse FOLDER < build.log`: the problems in saved output
    // from a tool that ran in FOLDER, as JSON
    if let [_, flag, cwd] = std::env::args().collect::<Vec<_>>().as_slice()
        && flag == "--parse"
    {
        return parse::saved_output(cwd);
    }
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mhde-backend: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let o = options()?;
    system::setup_path();
    // before the Node half starts: it reads the same file
    let config = Arc::new(config::Config::load(&o.root));

    // 127.0.0.1 only: this program can run a shell, so nothing outside this
    // computer may reach it. The token keeps out everything inside it.
    let listener = TcpListener::bind(("127.0.0.1", o.port)).await.map_err(|e| format!("port {}: {e}", o.port))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let origin = format!("http://127.0.0.1:{port}");
    let token = http::new_token()?;
    let url = format!("{origin}/?t={token}");

    let windows = Arc::new(rpc::Windows::default());
    let runs = Arc::new(run::Runs::default());
    let terminals = terminal::Terminals::new(windows.clone());
    let mut node = node::Node::start(&o.node, &o.root, windows.clone(), runs.clone(), terminals.clone()).await?;
    let state = Arc::new(state::State::open(paths::data_dir().join("state.json")));
    let builder = build::Builder::new(config.clone(), windows.clone(), runs.clone(), terminals.clone());
    let debugger = debugger::Debugger::new(windows.clone(), terminals.clone(), builder.clone());
    let lsp = lsp::Servers::new(windows.clone(), config.clone());
    let irc = irc::Irc::new(config.clone(), windows.clone());
    let mail = mail::Mail::new(config.clone(), windows.clone());
    tokio::spawn(irc.clone().start());
    let app = Arc::new(rpc::App { irc: irc.clone(), mail: mail.clone(), windows, learn: Arc::new(learn::Learn::new(builder.clone())), builder, debugger: debugger.clone(), node: node.sender(), state: state.clone(), runs: runs.clone(), terminals: terminals.clone(), update: Arc::new(update::Update::new(&o.root)),
        guides: Arc::new(guides::Guides::new(config.clone())), lsp: lsp.clone(), config, root: o.root.clone() });

    let server = http::router(app.clone(), o.root.join("web"), origin.clone(), token.clone());
    tokio::spawn(async move { axum::serve(listener, server).await });

    if o.child {
        println!("{}", serde_json::json!({ "port": port, "token": token, "origin": origin, "url": url }));
    } else {
        println!("MHDE (browser mode, Rust backend)\nOpen: {url}");
    }
    if let Some(file) = std::env::var_os("CPW_URL_FILE") {
        std::fs::write(&file, &url).map_err(|e| format!("CPW_URL_FILE: {e}"))?;
    }

    // Run until one of these happens
    tokio::select! {
        _ = asked_to_stop() => {}
        _ = stdin_closed(), if o.child => {}
        why = app.windows.all_closed() => println!("{why}"),
    }
    state.save_now();
    irc.stop().await;
    mail.disconnect().await;
    debugger.stop().await;
    terminals.stop_all();
    lsp.stop_all();
    runs.stop_all().await;
    node.stop().await;
    Ok(())
}

/// Ctrl+C, or `kill` (a Unix idea: Windows only has the first)
async fn asked_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Nothing is ever sent on stdin: it closing is the message
async fn stdin_closed() {
    // A thread of our own: tokio's stdin reads can't be cancelled, and would
    // hold up exiting after a signal
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = tx.send(());
    });
    let _ = rx.await;
}

/// Long enough for the Node half to end the programs it started
const STOP_TIME: Duration = Duration::from_secs(5);
