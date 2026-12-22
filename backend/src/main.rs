//! MHDE's backend.
//!
//! This program owns everything the window touches: the port, the token, the
//! page and the WebSocket. The window sends messages like
//! `{"id": 7, "m": "files.read", "p": {...}}`, and [`rpc`] gives each to the
//! module whose methods start that way.
//!
//! Reading order: `rpc` (messages in and out), `state` (the smallest group of
//! methods), `config`, `files`, `guides`, `git`, `http`, `parse`, `run`, `build`,
//! `terminal`, `gdb`, `debugger`, `lsp`, `learn`, `project`, `imap`, `mail`, `irc`,
//! `update`. `system` knows how Linux, OpenBSD and Windows differ.

mod about;
mod browser;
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
mod parse;
mod paths;
mod project;
mod roots;
mod rpc;
mod run;
mod sampling;
mod secrets;
mod security;
mod state;
mod system;
mod terminal;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::net::TcpListener;

/// What the command line can say. All of it is optional.
struct Options {
    /// The app's folder: the one with web/ in it
    root: PathBuf,
    /// 0: any free port
    port: u16,
    /// Started by the desktop app: say where we are as JSON, and stop when
    /// our stdin closes, so we never outlive it
    child: bool,
    /// Open a browser's window on a backend, rather than be one
    window: bool,
    /// Only say which browser
    check: bool,
}

fn options() -> Result<Options, String> {
    let mut o = Options { root: PathBuf::new(), port: 0, child: false, window: false, check: false };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--root" => o.root = value()?.into(),
            "--port" => o.port = value()?.parse().map_err(|e| format!("--port: {e}"))?,
            "--child" => o.child = true,
            "--window" => o.window = true,
            "--check" => o.check = true,
            _ => return Err(format!("unknown option {arg}\nusage: mhde-backend [--root DIR] [--port N] [--child] | --window [--check]")),
        }
    }
    if o.root.as_os_str().is_empty() {
        // backend/target/release/mhde-backend: the app is a few folders up
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let found = exe.ancestors().find(|d| d.join("web/index.html").is_file());
        o.root = found.ok_or("can't find the app's folder: use --root")?.to_path_buf();
    }
    // absolute, but not canonicalize(): on Windows that gives \\?\C:\..., which many programs can't use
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
    if o.window {
        return tokio::task::spawn_blocking(move || browser::open(&o.root, o.check)).await.map_err(|e| e.to_string())?;
    }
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
    let state = Arc::new(state::State::open(paths::data_dir().join("state.json")));
    let builder = build::Builder::new(config.clone(), windows.clone(), runs.clone(), terminals.clone());
    let debugger = debugger::Debugger::new(windows.clone(), terminals.clone(), builder.clone());
    let lsp = lsp::Servers::new(windows.clone(), config.clone());
    let irc = irc::Irc::new(config.clone(), windows.clone());
    let mail = mail::Mail::new(config.clone(), windows.clone());
    tokio::spawn(irc.clone().start());
    let app = Arc::new(rpc::App {
        learn: Arc::new(learn::Learn::new(builder.clone())),
        guides: Arc::new(guides::Guides::new(config.clone())),
        update: Arc::new(update::Update::new(&o.root)),
        root: o.root.clone(),
        state: state.clone(),
        runs: runs.clone(),
        terminals: terminals.clone(),
        debugger: debugger.clone(),
        lsp: lsp.clone(),
        irc: irc.clone(),
        mail: mail.clone(),
        windows,
        builder,
        config,
    });

    let server = http::router(app.clone(), o.root.join("web"), origin.clone(), token.clone());
    tokio::spawn(async move { axum::serve(listener, server).await });

    if o.child {
        println!("{}", serde_json::json!({ "port": port, "token": token, "origin": origin, "url": url }));
    } else {
        println!("MHDE (browser mode)\nOpen: {url}");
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
