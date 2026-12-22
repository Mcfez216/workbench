use super::*;

#[test]
fn a_character_cut_in_two() {
    for (bytes, left) in [(&b"abc"[..], 0), (b"a\xC3", 1), (b"a\xC3\xA9", 0), (b"\xE2\x82", 2), (b"\xE2\x82\xAC", 0), (b"\xF0\x9F\x98", 3), (b"\x80\x80\x80\x80", 0), (b"", 0), (b"\xFF", 0)] {
        assert_eq!(unfinished(bytes), left, "{bytes:x?}");
    }
}

#[cfg(unix)]
mod programs {
    use super::*;

    fn sh(script: &str, more: Value) -> Value {
        let mut p = json!({ "cmd": "/bin/sh", "args": ["-c", script], "cwd": "/", "env": { "PATH": std::env::var("PATH").unwrap() },
            "maxOut": 1000, "maxErr": 1000, "stopWhenFull": false, "quiet": true, "lines": false });
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    }
    async fn capture(script: &str, more: Value) -> Captured {
        Runs::default().capture(serde_json::from_value(sh(script, more)).unwrap()).await
    }

    #[tokio::test]
    async fn input_output_and_how_it_ended() {
        let c = capture("cat; echo oops >&2; exit 3", json!({ "input": "héllo" })).await;
        assert_eq!((c.out.as_str(), c.err.as_str(), c.code, c.signal), ("héllo", "oops\n", Some(3), None));
        let c = capture("kill -SEGV $$", json!({})).await;
        assert_eq!((c.code, c.signal), (None, Some(11)));
        let c = capture("", json!({ "cmd": "/no/such/program" })).await;
        assert_eq!((c.code, c.error.as_deref()), (Some(127), Some("spawn /no/such/program ENOENT")));
    }

    #[tokio::test]
    async fn stdout_then_stderr_stay_in_that_order() {
        for _ in 0..100 {
            let p = serde_json::from_value(sh("echo one; echo two >&2", json!({}))).unwrap();
            let done = Runs::default().stream(p, &Windows::default(), |_: &[String]| {}).await;
            assert_eq!(done.output.as_deref(), Some("one\ntwo\n"));
        }
    }

    #[tokio::test]
    async fn a_lot_each_way_at_once() {
        // more than a pipe holds, in and out: neither side may wait for the other
        let big = "x".repeat(MB);
        let c = capture("cat; cat /dev/null", json!({ "input": big, "maxOut": 2 * MB })).await;
        assert_eq!(c.out.len(), MB);
        // input that nobody reads
        assert_eq!(capture("exit 0", json!({ "input": big })).await.code, Some(0));
    }

    #[tokio::test]
    async fn the_time_limit_ends_what_the_program_started_too() {
        let c = capture("sleep 30 & sleep 30", json!({ "timeoutMs": 200 })).await;
        assert!(c.timed_out && c.signal == Some(9) && c.ms < 1500.0, "{c:?}");
        // even something that got away: setsid gives it a group of its own
        let c = capture("setsid sleep 4 & sleep 30", json!({ "timeoutMs": 200 })).await;
        assert!(c.timed_out && c.ms < 3500.0, "{c:?}");
    }

    #[tokio::test]
    async fn endless_output_is_stopped_and_cut() {
        let c = capture("yes é", json!({ "stopWhenFull": true })).await;
        assert!(c.too_much && !c.timed_out && c.out.len() <= 1000, "{c:?}");
    }

    #[tokio::test]
    async fn a_run_can_be_cancelled_and_its_lines_followed() {
        let runs = Runs::default();
        let windows = Windows::default();
        let lines = Mutex::new(Vec::new());
        let p = serde_json::from_value(sh("echo one; echo two; printf three; sleep 30", json!({ "lines": true, "title": "t" }))).unwrap();
        let stop = async {
            while lines.lock().unwrap().len() < 2 {
                sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(runs.cancel(r#"{"runId":"1"}"#).unwrap().get(), "true");
            assert_eq!(runs.cancel(r#"{"runId":"99"}"#).unwrap().get(), "false");
        };
        let (done, ()) = tokio::join!(runs.stream(p, &windows, |l| lines.lock().unwrap().extend_from_slice(l)), stop);
        assert_eq!((done.code, done.output.as_deref()), (128 + 15, Some("one\ntwo\nthree\n[stopped]\n")));
        assert!(done.stopped);
        assert_eq!(*lines.lock().unwrap(), ["one", "two", "three"]);
        assert!(runs.going.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn one_that_wont_stop_is_ended() {
        let runs = Runs::default();
        let windows = Windows::default();
        let p = serde_json::from_value(sh("trap '' TERM; echo no; while :; do sleep 0.1; done", json!({}))).unwrap();
        let stop = async {
            sleep(Duration::from_millis(300)).await;
            runs.cancel(r#"{"runId":"1"}"#).unwrap();
        };
        let (done, ()) = tokio::join!(runs.stream(p, &windows, |_| {}), stop);
        assert_eq!((done.code, done.stopped), (128 + 9, true));
    }
}
