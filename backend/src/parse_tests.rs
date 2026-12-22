//! One example of each kind of output. test/parity.js compares many more, real
//! and damaged, with what parse.js makes of them.

use serde_json::{Value, json};

use super::*;

/// The problems, as the window gets them
fn parse(text: &str) -> Value {
    let mut p = Parser::new("/w", None);
    for line in text.split('\n') {
        p.line(line);
    }
    let mut problems = json!(p.problems());
    for p in problems.as_array_mut().unwrap() {
        // Windows' own way of writing the same path
        let file = p["file"].as_str().unwrap_or("").replace('\\', "/");
        p["file"] = json!(file);
    }
    problems
}

/// Each problem as "file:line:col severity source message"
fn short(text: &str) -> Vec<String> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let one = |p: &Value| format!("{}:{}:{} {} {} {}", s(&p["file"]), p["line"], p["col"], s(&p["severity"]), s(&p["source"]), s(&p["message"]));
    parse(text).as_array().unwrap().iter().map(one).collect()
}

#[test]
fn every_pattern_compiles() {
    compile_all();
}

#[test]
fn compilers() {
    assert_eq!(short("a.cpp:12:5: error: expected ';' before 'return'\r"), ["/w/a.cpp:12:5 error compiler expected ';' before 'return'"]);
    assert_eq!(short("\x1b[1ma.c:3:\x1b[m warning: no newline"), ["/w/a.c:3:1 warning compiler no newline"]);
    assert_eq!(short("make[1]: Entering directory '/x'\n../b.c:1:2: error: e\nmake[1]: Leaving directory '/x'\nb.c:1:2: error: e"), ["/b.c:1:2 error compiler e", "/w/b.c:1:2 error compiler e"]);
    assert_eq!(short("hello.c(12): Error! E029: col(5) symbol 'x' has not been declared"), ["/w/hello.c:12:5 error watcom E029: symbol 'x' has not been declared"]);
}

#[test]
fn a_template_error_moves_to_your_line() {
    // g++ names your line first, clang afterwards
    let gcc = "t.cpp:6:11:   required from here\n/usr/include/c++/13/bits/stl_function.h:408:20: error: no match for 'operator<'";
    let clang = "/usr/include/c++/v1/map:372:16: error: invalid operands\n/w/t.cpp:6:11: note: in instantiation of 'x' requested here";
    let windows = clang.replace("/usr/", "/x/tools/llvm-mingw/");
    for (text, first_note) in [(gcc, "inside the library: stl_function.h:408"), (clang, "inside the library: map:372"), (&windows, "inside the library: map:372")] {
        let p = parse(text);
        assert_eq!((&p[0]["file"], &p[0]["line"], &p[0]["col"], &p[0]["moved"]), (&json!("/w/t.cpp"), &json!(6), &json!(11), &json!(true)));
        assert_eq!(p[0]["notes"][0]["message"], first_note);
    }
}

#[test]
fn linker_cmake_and_tests() {
    assert_eq!(
        short("/usr/bin/ld: x.o: in function `main':\n/w/main.cpp:7:(.text+0x1a): undefined reference to `add(int)'\ncollect2: error: ld returned 1 exit status"),
        ["/w/main.cpp:7:1 error ld undefined reference to `add(int)'"]
    );
    assert_eq!(short("/usr/bin/ld: cannot find -lnope: No such file"), [":0:0 error ld cannot find -lnope: No such file"]);
    assert_eq!(short("CMake Error at src/CMakeLists.txt:3 (add_library):\n  Cannot find source file:\n\n    nope.cpp"), ["/w/src/CMakeLists.txt:3:1 error cmake add_library: Cannot find source file:"]);
    assert_eq!(short("CMake Warning:\n  Manually-specified variables"), [":0:0 warning cmake CMake warning: Manually-specified variables"]);
    assert_eq!(short("/w/T.cpp:14: FAILED:\n  CHECK( f() == 2 )\nwith expansion:\n  0 == 2\n\n"), ["/w/T.cpp:14:1 error test test failed: CHECK( f() == 2 ) → 0 == 2"]);
}

#[test]
fn sanitizers() {
    let p = parse(
        "==9==ERROR: AddressSanitizer: heap-use-after-free on address 0x60 at pc 0x55\nREAD of size 4\n    #0 0x5f in memcpy /usr/lib/asan_x.cpp:3\n    #1 0x55 in main /w/s.cpp:9:12\n\
         freed by thread T0 here:\n    #1 0x55 in drop /w/s.cpp:8\nSUMMARY: x\n==9==ABORTING",
    );
    assert_eq!(p[0]["message"], "ASan: heap-use-after-free (in main)");
    assert_eq!(p[0]["notes"], json!([{ "stage": "freed by thread", "file": "/w/s.cpp", "line": 8, "col": 1, "message": "freed here (in drop)" }]));
    assert_eq!(short("s.cpp:6:9: runtime error: signed integer overflow"), ["/w/s.cpp:6:9 error ubsan UBSan: signed integer overflow"]);

    // Windows, and a user name with a space in it
    assert_eq!(
        short("==9==ERROR: AddressSanitizer: heap-use-after-free on address 0x60 at pc 0x55\r\n    #0 0x7ff6 in main C:\\Users\\Jo Bloggs\\s.cpp:9:12\r\n==9==ABORTING"),
        ["C:/Users/Jo Bloggs/s.cpp:9:12 error asan ASan: heap-use-after-free (in main)"]
    );

    let p = parse(
        "WARNING: ThreadSanitizer: data race (pid=1)\n  Write of size 4 at 0x5f by thread T2:\n    #0 work() /w/r.cpp:7 (r+0x13)\n\
         \x20 Previous write of size 4 at 0x5f by thread T1:\n    #0 work() /w/r.cpp:8 (r+0x13)\n  Location is global 'count' of size 4\nSUMMARY: ThreadSanitizer: x",
    );
    assert_eq!(p[0]["message"], "TSan: data race (a write in thread T2, in work()): the variable count");
    assert_eq!(p[0]["notes"][0]["message"], "the other access: a write in thread T1 (in work())");
}

#[test]
fn rust() {
    let p = parse(
        "error[E0382]: borrow of moved value: `s`\n --> src/main.rs:5:20\n  |\n3 |     let t = s;\n  |             - value moved here\n5 |     println!(\"{s}\");\n\
         \x20 |                ^ value borrowed here after move\n  = help: consider cloning\nerror: could not compile `x`",
    );
    assert_eq!(p.as_array().unwrap().len(), 1);
    assert_eq!((&p[0]["source"], &p[0]["code"]), (&json!("rustc E0382"), &json!("E0382")));
    let notes: Vec<_> = p[0]["notes"].as_array().unwrap().iter().map(|n| (n["line"].as_u64().unwrap(), n["message"].as_str().unwrap())).collect();
    assert_eq!(notes, [(3, "value moved here"), (5, "value borrowed here after move"), (0, "help: consider cloning")]);

    assert_eq!(
        short("thread 'main' panicked at src/main.rs:4:5:\nindex out of bounds\nnote: run with `RUST_BACKTRACE=1`"),
        ["/w/src/main.rs:4:5 error panic panicked: index out of bounds"]
    );
    assert_eq!(short("thread 't::a' panicked at /rustc/abc/library/x.rs:1:2:\nboom")[0], ":1:2 error panic test t::a panicked: boom");
}

#[test]
fn ordinary_output_is_not_a_problem() {
    assert_eq!(short("hello\n[ 50%] Building CXX object\n12:30: see you\nwarning: build failed\n\n"), Vec::<String>::new());
}
