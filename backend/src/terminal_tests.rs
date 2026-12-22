use super::*;
use crate::rpc::Window;

struct Desk {
    terminals: Arc<Terminals>,
    outbox: tokio::sync::mpsc::UnboundedReceiver<Arc<str>>,
    window: Window,
}

impl Desk {
    fn new() -> Self {
        let windows = Arc::new(Windows::default());
        let (window, outbox) = Window::new();
        windows.add(window.clone());
        Desk { terminals: Terminals::new(windows), outbox, window }
    }
    fn open(&self, argv: &[&str], more: Value) -> String {
        let mut p = json!({ "cwd": "/", "title": "t", "argv": argv, "rows": 24, "cols": 80, "env": std::env::vars().collect::<BTreeMap<_, _>>(), "watch": false, "wantTty": false });
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.terminals.open(serde_json::from_value(p).unwrap()).id
    }
    fn call(&self, method: &str, params: Value) -> Value {
        let mut got = Value::Null;
        self.terminals.call(method, &params.to_string(), |r| got = serde_json::from_str(r.unwrap().get()).unwrap());
        got
    }
    /// The next event, as the window gets it
    fn next(&mut self) -> Option<(String, Value)> {
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if let Ok(text) = self.outbox.try_recv() {
                self.window.sent(text.len());
                let mut v: Value = serde_json::from_str(&text).unwrap();
                return Some((v["ev"].as_str().unwrap().into(), v["d"].take()));
            }
            thread::sleep(Duration::from_millis(1));
        }
        None
    }
    /// Everything it prints, until `done` says so; or until it ends, with the code
    fn print_until(&mut self, done: impl Fn(&str) -> bool) -> (String, Option<u64>) {
        let mut all = String::new();
        while let Some((ev, d)) = self.next() {
            match ev.as_str() {
                "pty.data" => all += d["data"].as_str().unwrap(),
                "pty.exit" => return (all, d["code"].as_u64()),
                _ => {}
            }
            if done(&all) {
                return (all, None);
            }
        }
        panic!("nothing more came after: {all:?}");
    }
}

fn running(pid: &str) -> bool {
    // a process that has ended but hasn't been collected yet doesn't count
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z"))
}

#[test]
fn typing_resizing_and_the_exit_code() {
    let mut d = Desk::new();
    let id = d.open(&["sh", "-c", "read x; echo got $x; stty size; read x; stty size; exit 3"], json!({ "rows": 30, "cols": 77 }));
    assert_eq!(d.call("pty.write", json!({ "id": id, "data": "é→😀\r" })), true);
    assert!(d.print_until(|s| s.contains("30 77")).0.contains("got é→😀\r\n"));
    // the id as a number, and a silly size
    assert_eq!(d.call("pty.resize", json!({ "id": id.parse::<u64>().unwrap(), "rows": 0, "cols": 5000 })), true);
    d.call("pty.write", json!({ "id": id, "data": "\r" }));
    let (text, code) = d.print_until(|_| false);
    assert!(text.contains("1 1000"), "{text}");
    assert_eq!(code, Some(3));
    // it ended at once, so it stays to be read
    let list = d.call("pty.list", json!({}));
    assert_eq!((&list[0]["alive"], &list[0]["code"]), (&json!(false), &json!(3)));
    assert_eq!(d.call("pty.write", json!({ "id": id, "data": "x" })), false);
    assert_eq!(d.call("pty.close", json!({ "id": id })), true);
    assert_eq!(d.call("pty.list", json!({})), json!([]));
    assert_eq!(d.call("pty.close", json!({ "id": id })), false);
}

#[test]
fn a_program_that_is_not_there_and_one_that_crashes() {
    let mut d = Desk::new();
    d.open(&["no-such-program"], json!({}));
    let (text, code) = d.print_until(|_| false);
    assert!(text == "no-such-program: No such file or directory\r\n" && code == Some(127), "{text}");
    d.open(&["/etc/passwd"], json!({}));
    assert_eq!(d.print_until(|_| false).0, "/etc/passwd: Permission denied\r\n");
    d.open(&["sh", "-c", "kill -SEGV $$"], json!({}));
    assert_eq!(d.print_until(|_| false).1, Some(128 + 11));
}

#[test]
fn closing_ends_the_foreground_program_even_one_that_ignores_it() {
    let mut d = Desk::new();
    let id = d.open(&["bash", "--norc", "-i"], json!({}));
    // a group of its own in the foreground, which ignores the hang-up
    d.call("pty.write", json!({ "id": id, "data": "bash -c 'trap \"\" HUP; echo pid=$$.; while :; do sleep 0.1; done'\r" }));
    let digits = |s: &str| s.split("pid=").filter_map(|p| p.split_once('.')).map(|(n, _)| n.to_string()).find(|n| n.parse::<u32>().is_ok());
    let pid = digits(&d.print_until(|s| digits(s).is_some()).0).unwrap();
    assert!(running(&pid));
    d.call("pty.close", json!({ "id": id }));
    let since = Instant::now();
    while running(&pid) {
        assert!(since.elapsed() < Duration::from_secs(5), "{pid} is still running");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_background_job_does_not_keep_the_tab() {
    let mut d = Desk::new();
    d.open(&["sh", "-c", "(trap '' HUP; sleep 6) & exit 0"], json!({}));
    let since = Instant::now();
    assert_eq!(d.print_until(|_| false).1, Some(0));
    assert!(since.elapsed() < Duration::from_secs(4));
}

#[test]
fn a_flood_waits_for_the_window() {
    let mut d = Desk::new();
    let id = d.open(&["yes"], json!({}));
    thread::sleep(Duration::from_millis(700)); // the window isn't reading
    let ahead = d.terminals.windows.behind();
    assert!(ahead > AHEAD / 2 && ahead < 2 * AHEAD, "{ahead}");
    d.call("pty.write", json!({ "id": id, "data": "\x03" }));
    assert_eq!(d.print_until(|_| false).1, Some(128 + 2));
    let list = d.call("pty.list", json!({}));
    assert!(list[0]["replay"].as_str().unwrap().len() <= REPLAY);
}

#[test]
fn a_reloaded_window_misses_nothing_and_gets_nothing_twice() {
    let mut d = Desk::new();
    d.open(&["sh", "-c", "i=0; while [ $i -lt 20000 ]; do echo $i; i=$((i+1)); done"], json!({}));
    let mut seen = 0;
    for _ in 0..50 {
        // what came before the list, then the list: together, everything so far
        let all = d.terminals.lock();
        let replay = all.list()[0]["replay"].as_str().unwrap().len();
        while let Ok(text) = d.outbox.try_recv() {
            d.window.sent(text.len());
            let v: Value = serde_json::from_str(&text).unwrap();
            seen += v["d"]["data"].as_str().map_or(0, str::len);
        }
        assert_eq!(seen, replay);
        drop(all);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_crash_in_a_watched_program_becomes_a_problem() {
    let mut d = Desk::new();
    d.open(&["printf", "s.c:6:9: runtime error: signed integer overflow\\n"], json!({ "watch": true, "cwd": "/tmp" }));
    loop {
        let (ev, v) = d.next().expect("a problem");
        if ev == "build.runtime" {
            assert_eq!((&v["title"], &v["problems"][0]["file"], &v["problems"][0]["line"]), (&json!("t"), &json!("/tmp/s.c"), &json!(6)));
            return;
        }
    }
}

#[test]
fn the_device_for_the_debugger() {
    let d = Desk::new();
    let p = json!({ "cwd": "/", "title": "t", "argv": ["sleep", "5"], "rows": 24, "cols": 80, "env": { "PATH": "/usr/bin:/bin" }, "watch": false, "wantTty": true });
    let o = d.terminals.open(serde_json::from_value(p).unwrap());
    assert!(o.tty.unwrap().as_str().unwrap().starts_with("/dev/"));
    d.terminals.stop_all();
}

/// As `Builder::run_program` has it
fn a_program(d: &Desk, command: &str) -> String {
    let script = format!("trap : INT\n{command}\nprintf '{EXITED}%s]' $?\nread -r _");
    d.open(&["sh", "-c", &script], json!({ "watch": true }))
}

#[test]
fn stopping_a_program_leaves_what_it_said() {
    let mut d = Desk::new();
    for (command, status) in [("sh -c 'echo going; exec sleep 60'", 130), (r#"sh -c 'trap "" INT; echo going; while :; do sleep 0.1; done'"#, 137)] {
        let id = a_program(&d, command);
        d.print_until(|s| s.contains("going"));
        assert_eq!(d.call("pty.list", json!({}))[0]["program"], true);
        assert_eq!(d.call("pty.stop", json!({ "id": id })), true);
        let (text, code) = d.print_until(|s| s.contains("status 1"));
        assert_eq!(code, None, "the terminal is still there");
        assert!(text.contains(&format!("{EXITED}{status}]")), "{text}");
        assert_eq!(d.next().unwrap().0, "pty.over");
        assert_eq!(d.call("pty.stop", json!({ "id": id })), false, "nothing left to stop");
        d.call("pty.close", json!({ "id": id }));
        while d.next().unwrap().0 != "pty.exit" {}
    }
}
