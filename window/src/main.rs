//! MHDE's window. The app is a page that the backend serves; this program
//! starts the backend and shows that page in the web view the system already
//! has: Edge's on Windows (WebView2), WebKitGTK on Linux.
//!
//! The window only ever shows the app's own page. A link to anywhere else opens
//! in your browser. YouTube Music has a window of its own, with cookies of its
//! own, that can't talk to the app.
//!
//! The page and this program talk in small JSON messages (web/src/desktop.js):
//!
//! ```text
//! page -> here   {"do":"here"}      it loaded
//!                {"do":"fullscreen"}  {"do":"devtools"}  {"do":"music","url":"https://..."}
//!                {"do":"asking"}  {"do":"quit"}          (after mhdeClosing)
//! here -> page   mhdeClosing()       you closed the window: may it go?
//!                mhdeMusic("title")  what's playing; null when its window closes
//! ```

// a windowed program: no console on Windows
#![cfg_attr(windows, windows_subsystem = "windows")]

mod backend;
mod links;

use std::fs::{self, File, TryLockError};
use std::cell::Cell;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use backend::{Address, Backend, Parts};
use serde_json::{Value, json};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const TITLE: &str = "McFez's HomeBrew Development Environment (MHDE)";
/// How long the page gets to answer when you close the window
const PATIENCE: Duration = Duration::from_secs(3);
/// How long the page gets to load, before trying again and then saying so
const LOADING: Duration = Duration::from_secs(15);

/// What wakes the window's thread
enum Msg {
    Backend(Result<(Backend, Address), String>),
    Page(String),
    MusicTitle(String),
    /// A wait is over
    Look,
    /// MHDE was started again: show this window instead of a second one
    StartedAgain,
}

fn main() {
    let data = data_dir().join("window");
    let _ = fs::create_dir_all(&data);
    let Some(only) = Only::here(&data) else { return };
    settle_linux();
    let parts = match parts(&data) {
        Ok(p) => p,
        Err(e) => return cannot_start(&e),
    };

    let events = EventLoopBuilder::<Msg>::with_user_event().build();
    only.listen(events.create_proxy());
    let to = events.create_proxy();
    thread::spawn(move || to.send_event(Msg::Backend(parts.start())));

    let mut app: Option<App> = None;
    let mut backend: Option<Backend> = None;
    let page = events.create_proxy();
    events.run(move |event, target, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Msg::Backend(started)) => {
                let shows = match started {
                    Ok((b, address)) => {
                        backend = Some(b);
                        Shows::App(address)
                    }
                    Err(e) => Shows::Problem(e),
                };
                match App::open(target, &page, &data, shows) {
                    Ok(a) => app = Some(a),
                    Err(e) => {
                        cannot_start(&e);
                        *flow = ControlFlow::Exit;
                    }
                }
            }
            Event::LoopDestroyed => {
                drop(app.take());
                drop(backend.take()); // it saves and stops
            }
            event => {
                if let Some(app) = &mut app
                    && app.is_over(event, target)
                {
                    *flow = ControlFlow::Exit;
                }
            }
        }
    });
}

enum Shows {
    App(Address),
    Problem(String),
}

struct App {
    // A web view goes before its window, and what it keeps on disk after both
    view: WebView,
    window: Window,
    music: Option<Music>,
    /// You closed the window: when to stop waiting for the page
    closing: Option<Instant>,
    /// When to stop waiting for the page to load, and how often it was tried
    arrives: Option<(Instant, u32)>,
    /// None when there's only a problem to show
    address: Option<Address>,
    /// Lets our own "it didn't load" page in
    gave_up: Rc<Cell<bool>>,
    to: EventLoopProxy<Msg>,
    data: PathBuf,
    _kept: WebContext,
}

impl App {
    fn open(target: &EventLoopWindowTarget<Msg>, to: &EventLoopProxy<Msg>, data: &Path, shows: Shows) -> Result<App, String> {
        let window = window(target, TITLE, 1440.0, 900.0)?;
        let mut kept = WebContext::new(Some(data.join("app")));
        let mut builder = WebViewBuilder::new_with_web_context(&mut kept)
            .with_background_color((31, 44, 90, 255))
            .with_devtools(true)
            .with_clipboard(true)
            .with_focused(true);
        let mut address = None;
        let gave_up = Rc::new(Cell::new(false));
        match shows {
            Shows::App(a) => {
                let Address { origin, url } = address.insert(a);
                let own = format!("{origin}/");
                let (mine, page, over) = (own.clone(), to.clone(), gave_up.clone());
                builder = builder
                    .with_url(&*url)
                    .with_initialization_script_for_main_only("window.mhdeWindow = { send: (m) => window.ipc.postMessage(JSON.stringify(m)) };", true)
                    .with_ipc_handler(move |request| {
                        if request.uri().to_string().starts_with(&mine) {
                            let _ = page.send_event(Msg::Page(request.into_body()));
                        }
                    })
                    .with_navigation_handler(move |url| {
                        let ours = url.starts_with(&own) || over.get();
                        if !ours {
                            links::open_outside(&url);
                        }
                        ours
                    })
                    .with_new_window_req_handler(|url, _| {
                        links::open_outside(&url);
                        NewWindowResponse::Deny
                    });
            }
            Shows::Problem(why) => builder = builder.with_html(problem_page(&why)),
        }
        #[cfg(windows)]
        {
            use wry::WebViewBuilderExtWindows;
            // The page has its own meaning for F5, Ctrl+P, F3... And it's always
            // on this computer, so a company proxy never gets to swallow it.
            // (The first argument is what wry passes when it's given none.)
            builder = builder
                .with_browser_accelerator_keys(false)
                .with_additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --no-proxy-server");
        }
        let view = put(builder, &window)?;
        look_after(LOADING, to);
        window.set_visible(true);
        window.set_focus();
        let _ = view.focus();
        Ok(App { view, window, music: None, closing: None, arrives: address.is_some().then(|| (Instant::now() + LOADING, 1)), address, gave_up, to: to.clone(), data: data.into(), _kept: kept })
    }

    /// Security software can drop the first request, or all of them
    fn check_arrival(&mut self) {
        let (Some((when, tries)), Some(address)) = (self.arrives, &self.address) else { return };
        if Instant::now() < when {
            return;
        }
        if tries < 2 {
            self.arrives = Some((Instant::now() + LOADING, tries + 1));
            look_after(LOADING, &self.to);
            let _ = self.view.load_url(&address.url);
            return;
        }
        let host = address.origin.trim_start_matches("http://");
        let answers = match TcpStream::connect(host) {
            Ok(_) => "The server itself answers, so something is stopping the window reaching it.".into(),
            Err(e) => format!("The server doesn't answer: {e}."),
        };
        let program = std::env::current_exe().unwrap_or_default();
        let why = format!(
            "The window couldn't load the app's page from its own local server ({host}).\n{answers}\n\n\
             On a work computer this is usually security software (antivirus \"web protection\", or a network security client) \
             blocking connections to 127.0.0.1. Ask IT to allow this program to talk to 127.0.0.1:\n\n  {}",
            program.display()
        );
        let _ = fs::write(self.data.join("start.log"), &why);
        self.gave_up.set(true);
        let _ = self.view.load_html(&problem_page(&why));
        (self.arrives, self.address) = (None, None);
    }

    /// Whether that was the end
    fn is_over(&mut self, event: Event<Msg>, target: &EventLoopWindowTarget<Msg>) -> bool {
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, window_id, .. } => {
                if window_id != self.window.id() {
                    self.music = None;
                    self.tell("mhdeMusic", &Value::Null);
                    return false;
                }
                if self.address.is_none() {
                    return true;
                }
                self.closing = Some(Instant::now() + PATIENCE);
                look_after(PATIENCE, &self.to);
                // no mhdeClosing: the page never got as far as having anything to lose
                let _ = self.view.evaluate_script("window.mhdeClosing ? window.mhdeClosing() : window.mhdeWindow.send({ do: 'quit' })");
            }
            Event::UserEvent(Msg::Page(text)) => {
                let m: Value = serde_json::from_str(&text).unwrap_or_default();
                match m["do"].as_str().unwrap_or("") {
                    "quit" => return true,
                    "here" => self.arrives = None,
                    // it's asking you what to do about unsaved files
                    "asking" => self.closing = None,
                    "fullscreen" => {
                        let full = self.window.fullscreen().is_none();
                        self.window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
                    }
                    "devtools" => self.view.open_devtools(),
                    "music" => self.play(m["url"].as_str().unwrap_or(""), target),
                    _ => {}
                }
            }
            Event::UserEvent(Msg::MusicTitle(title)) if self.music.is_some() => self.tell("mhdeMusic", &json!(title)),
            Event::UserEvent(Msg::StartedAgain) => {
                self.window.set_minimized(false);
                self.window.set_focus();
            }
            _ => {}
        }
        self.check_arrival();
        self.closing.is_some_and(|t| Instant::now() >= t)
    }

    fn tell(&self, function: &str, value: &Value) {
        let _ = self.view.evaluate_script(&format!("window.{function} && window.{function}({value})"));
    }

    fn play(&mut self, url: &str, target: &EventLoopWindowTarget<Msg>) {
        if let Some(m) = &self.music {
            m.window.set_minimized(false);
            m.window.set_focus();
        } else if links::is_music(url) {
            match Music::open(target, &self.to, &self.data, url) {
                Ok(m) => self.music = Some(m),
                Err(e) => eprintln!("music: {e}"),
            }
        }
    }
}

/// tao's own timer (ControlFlow::WaitUntil) doesn't wake an idle window on Linux
fn look_after(time: Duration, to: &EventLoopProxy<Msg>) {
    let to = to.clone();
    thread::spawn(move || {
        thread::sleep(time);
        let _ = to.send_event(Msg::Look);
    });
}

struct Music {
    _view: WebView,
    window: Window,
    _kept: WebContext,
}

impl Music {
    fn open(target: &EventLoopWindowTarget<Msg>, to: &EventLoopProxy<Msg>, data: &Path, url: &str) -> Result<Music, String> {
        let window = window(target, "YouTube Music", 1000.0, 700.0)?;
        let mut kept = WebContext::new(Some(data.join("music")));
        let to = to.clone();
        let builder = WebViewBuilder::new_with_web_context(&mut kept)
            .with_url(url)
            .with_autoplay(true)
            .with_navigation_handler(|url| {
                let ours = links::is_music(&url);
                if !ours {
                    links::open_outside(&url);
                }
                ours
            })
            .with_new_window_req_handler(|url, _| {
                links::open_outside(&url);
                NewWindowResponse::Deny
            })
            .with_document_title_changed_handler(move |title| {
                let _ = to.send_event(Msg::MusicTitle(title));
            });
        let view = put(builder, &window)?;
        window.set_visible(true);
        Ok(Music { _view: view, window, _kept: kept })
    }
}

/// Hidden until there's something in it
fn window(target: &EventLoopWindowTarget<Msg>, title: &str, width: f64, height: f64) -> Result<Window, String> {
    let size = |w, h| LogicalSize::new(w, h);
    WindowBuilder::new()
        .with_title(title)
        .with_inner_size(size(width, height))
        .with_min_inner_size(size(width.min(800.0), 500.0))
        .with_window_icon(icon())
        .with_visible(false)
        .build(target)
        .map_err(|e| format!("Couldn't open a window: {e}"))
}

fn put(builder: WebViewBuilder, window: &Window) -> Result<WebView, String> {
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().ok_or("the window has nowhere to put the page")?)
    };
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(window);
    view.map_err(|e| {
        let hint = if cfg!(windows) { "\n\nIt needs Microsoft's WebView2, which comes with Windows 11 and Edge. If it's missing: https://go.microsoft.com/fwlink/p/?LinkId=2124703" } else { "" };
        format!("The system's web view didn't start: {e}{hint}")
    })
}

fn icon() -> Option<Icon> {
    let mut image = png::Decoder::new(std::io::Cursor::new(include_bytes!("../../build/icon.png")));
    image.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut image = image.read_info().ok()?;
    let mut pixels = vec![0; image.output_buffer_size()?];
    let frame = image.next_frame(&mut pixels).ok()?;
    pixels.truncate(frame.buffer_size());
    Icon::from_rgba(pixels, frame.width, frame.height).ok()
}

// ---- before there's a window ---------------------------------------------------

/// Where the app keeps its own data: the same rule as backend/src/paths.rs
fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    base.unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".local").join("share")).join("cpp-path-workbench")
}

/// `mhde [--root DIR] [--node PROGRAM]`
fn parts(data: &Path) -> Result<Parts, String> {
    let (mut root, mut node) = (None, None);
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--root") => root = args.next().map(PathBuf::from),
            Some("--node") => node = args.next().map(PathBuf::from),
            _ => return Err(format!("Unknown option {}\nusage: mhde [--root DIR] [--node PROGRAM]", arg.display())),
        }
    }
    // window/target/release/mhde: the app is a few folders up
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let found = || exe.ancestors().find(|d| d.join("server").join("bridge.js").is_file()).map(PathBuf::from);
    let root = root.or_else(found).ok_or("Can't find the app's folder: use --root")?;
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    // the Windows installer's own Node.js: ...\CppPathWorkbenchNative\{app,tools\node}
    let installed = root.parent().map(|d| d.join("tools").join("node").join("node.exe")).filter(|p| p.is_file());
    Ok(Parts { root, node: node.or(installed).unwrap_or("node".into()), log: data.join("backend.log") })
}

/// One window at a time: the first holds a lock, and listens on a port that the
/// next one knocks on
struct Only {
    lock: File,
    port: Option<TcpListener>,
}

impl Only {
    fn here(data: &Path) -> Option<Only> {
        let lock = File::options().create(true).truncate(false).write(true).open(data.join("window.lock"));
        let lock = lock.map_err(|e| cannot_start(&format!("{}: {e}", data.display()))).ok()?;
        let note = data.join("window.port");
        if let Err(TryLockError::WouldBlock) = lock.try_lock() {
            let port = fs::read_to_string(&note).ok().and_then(|p| p.trim().parse::<u16>().ok());
            let _ = port.map(|p| TcpStream::connect(("127.0.0.1", p)));
            return None;
        }
        let port = TcpListener::bind(("127.0.0.1", 0)).ok();
        if let Some(Ok(address)) = port.as_ref().map(TcpListener::local_addr) {
            let _ = fs::write(&note, address.port().to_string());
        }
        Some(Only { lock, port })
    }

    fn listen(self, to: EventLoopProxy<Msg>) {
        thread::spawn(move || {
            let _held = self.lock; // for as long as the program runs
            for _knock in self.port.iter().flat_map(TcpListener::incoming) {
                let _ = to.send_event(Msg::StartedAgain);
            }
            loop {
                thread::park();
            }
        });
    }
}

/// Things the Linux web view reads from the environment
fn settle_linux() {
    #[cfg(target_os = "linux")]
    {
        let set = |k: &str, v: &str| {
            if std::env::var_os(k).is_none() {
                // SAFETY: called at the start of main, before there are other threads
                unsafe { std::env::set_var(k, v) };
            }
        };
        // the page is on this computer: not through a proxy
        for k in ["no_proxy", "NO_PROXY"] {
            let old = std::env::var(k).unwrap_or_default();
            if !old.split(',').any(|h| h.trim() == "127.0.0.1") {
                let new = if old.is_empty() { "127.0.0.1,localhost".into() } else { format!("{old},127.0.0.1,localhost") };
                // SAFETY: as above
                unsafe { std::env::set_var(k, new) };
            }
        }
        if fs::read_to_string("/proc/version").is_ok_and(|v| v.to_lowercase().contains("microsoft")) {
            // WSLg: many graphics drivers give a blank window otherwise, X11 is
            // drawn more smoothly, and sound needs a longer buffer not to crackle
            set("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
            set("GDK_BACKEND", "x11");
            set("PULSE_LATENCY_MSEC", "60");
        }
    }
}

fn problem_page(why: &str) -> String {
    let why = why.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        "<!doctype html><meta charset=utf-8><title>MHDE</title><body style='background:#1f2c5a;color:#e8e8e8;font:16px system-ui;margin:3em;max-width:50em'>\
         <h1 style='font-size:1.4em'>MHDE couldn't start</h1><pre style='white-space:pre-wrap;user-select:text'>{why}</pre>"
    )
}

/// Without even a window to say it in
fn cannot_start(why: &str) {
    eprintln!("mhde: {why}");
    let _ = fs::write(data_dir().join("window").join("start.log"), why);
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: both texts end in 0 and outlive the call
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(why).as_ptr(), wide("MHDE couldn't start").as_ptr(), MB_ICONERROR) };
    }
}
