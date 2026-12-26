//! The tutorial's steps

pub struct Step {
    /// What it's remembered by when you tick it off
    pub id: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    /// Buttons: what it says, the command, and its argument (or "")
    pub actions: &'static [(&'static str, &'static str, &'static str)],
}

#[rustfmt::skip]
pub const STEPS: &[Step] = &[
    Step {
        id: "look",
        title: "Pick a look",
        body: "The blue installer, Turbo C++, Norton Commander, amber and green CRTs, Studio 2005 and Classic 98 from the Windows years, and modern dark and light ones. The retro ones use soft colours that are easy on an LCD; Options → Retro colours has the authentic VGA palette, and Options → Retro font a smooth font that works at any size.",
        actions: &[],
    },
    Step {
        id: "lang",
        title: "C, C++ or Rust?",
        body: "The switch at the left of the toolbar picks the language you're working in. You can also press Ctrl+Shift+J, or click the language on the status line. New files, new projects, the sandbox and the judge all follow it. A .c file is always C, a .cpp file is always C++, and a .rs file is always Rust. Settings has each language's compiler and version.",
        actions: &[("C", "lang.set", "c"), ("C++", "lang.set", "cpp"), ("Rust", "lang.set", "rust")],
    },
    Step {
        id: "exercises",
        title: "Do an exercise, one step at a time",
        body: "Learn (on the toolbar) lists the exercises: C basics, C++ basics, a security lab and capture-the-flag puzzles. Each opens your file beside its steps; F7 checks it and says exactly what came back (\"got 4, expected 5\"). Hints come one at a time; a passed step opens the next. The sanitizers are on, so a memory bug fails a step too.",
        actions: &[("Exercises", "learn.show", ""), ("First functions", "exercise.open", "c-first-functions")],
    },
    Step {
        id: "focus",
        title: "Focus, and where you were",
        body: "Ctrl+Shift+G: name the one thing you're doing, pick 10, 25 or 45 minutes, and everything else hides until you're done; messages wait. When you come back after a while, \"Where was I?\" shows your file, your exercise and the note you left. Settings → Comfort: quiet mode, reduced motion, relaxed spacing, a reading font, break reminders.",
        actions: &[("Focus", "focus.toggle", ""), ("Where was I?", "help.where", ""), ("Comfort settings", "app.settings", "")],
    },
    Step {
        id: "memory",
        title: "See memory",
        body: "Learn → Visualise memory runs a program one line at a time and draws its variables as boxes and its pointers as arrows: the stack, the heap, NULL. ← and → step backwards and forwards. The best way to understand pointers.",
        actions: &[("Visualise memory", "memviz.open", ""), ("C, C++ and Rust side by side", "learn.compare", "")],
    },
    Step {
        id: "security",
        title: "Security, hands on",
        body: "The Security menu: what protections a program was built with (and the same program three ways), a look inside a binary (sections, symbols, strings, disassembly), fuzzing with libFuzzer, and the CERT secure-coding checks. gets, strcpy and friends are underlined in the editor. The security lab and the capture-the-flag puzzles are in Learn.",
        actions: &[("Hardening", "security.compare", ""), ("Inspect a binary", "security.inspect", "")],
    },
    Step {
        id: "palette",
        title: "Find any command by name",
        body: "Ctrl+Shift+P opens the command palette: type a few letters of anything the menus have (build, valgrind, theme, vault...) and press Enter. Each row shows its key, so you pick up the shortcuts as you go.",
        actions: &[("Command palette", "app.palette", "")],
    },
    Step {
        id: "folders",
        title: "Copy the vault's code out, and point the app at it",
        body: "CPP Start Here: your working copy of _code lives outside the vault, in ~/cpp-path. This copies it (never overwriting anything you already have) and makes it the workspace. File → Add folder puts more folders beside it in Files.",
        actions: &[("Copy the code to ~/cpp-path", "vault.copyCode", ""), ("Settings", "app.settings", "")],
    },
    Step {
        id: "vaults",
        title: "Open all your vaults",
        body: "Guides shows every vault you add, side by side, each in its own section: the CPP-Path vault, a C course, your own notes. Links in a note stay inside its vault; search and the flashcards cover them all (or one).",
        actions: &[("Add a vault", "vault.add", ""), ("Guides", "guides.show", "")],
    },
    Step {
        id: "newproj",
        title: "Start a project of your own",
        body: "File → New project makes a project for you. In C or C++ it's a CMake project, and in Rust it's a Cargo project. Choose a program, or a library with tests that F7 runs. It can start a git repository too.",
        actions: &[("New project...", "project.new", ""), ("New file...", "file.new", "")],
    },
    Step {
        id: "tools",
        title: "Check the tools are installed",
        body: "g++, CMake, gdb, clangd, clang-tidy and cppcheck (note 0.1). This lists what's missing and the line that installs it (apt on Ubuntu, dnf on Fedora).",
        actions: &[("Which tools are installed?", "help.tools", "")],
    },
    Step {
        id: "build",
        title: "Configure, build, and see 60 tests pass",
        body: "Alt+F9 configures (the first time it fetches Catch2, so it takes a minute), F9 builds. F7 runs ctest: the library and the five projects' solutions, 60 tests, all green. Milestone M1 in CPP Start Here.",
        actions: &[("Configure (Alt+F9)", "build.configure", ""), ("Build (F9)", "build.build", ""), ("Run the tests (F7)", "test.all", "")],
    },
    Step {
        id: "hello",
        title: "Run something in the sandbox",
        body: "F4 opens the sandbox, a scratch file for the language you're in. Ctrl+F9 runs it in the terminal. \"Assembly\" shows what the compiler made of it, line by line. In C and C++, the memory checkers are on, and \"Valgrind\" runs it under memcheck. In Rust, every index and overflow is checked.",
        actions: &[("C++ sandbox", "sandbox.open", "Hello, C++"), ("C sandbox", "sandbox.open", "Hello, C"), ("Rust sandbox", "sandbox.open", "Hello, Rust")],
    },
    Step {
        id: "break",
        title: "Break something on purpose",
        body: "Load \"Break it: dangling reference into a vector\". AddressSanitizer stops the program; the line turns red in the editor and lands in Problems. The ship's computer shouting \"proximity alert\" before you hit the asteroid.",
        actions: &[("Load the broken program", "sandbox.open", "Break it: dangling reference into a vector (ASan)")],
    },
    Step {
        id: "guide",
        title: "Read with the guides open",
        body: "F1 shows your vault. Code blocks have buttons: \"Try in sandbox\" for programs, \"Paste into terminal\" for commands (_code becomes your ~/cpp-path; it waits for you to press Enter). _code/... paths open your copy of the file.",
        actions: &[("CPP Start Here", "guides.open", "CPP Start Here"), ("1.01 The compile-link model", "guides.open", "1.01 Why CPP and the Compile-Link Model")],
    },
    Step {
        id: "project",
        title: "Turn a project stub green",
        body: "The Tests sidebar lists P01-P05. ▶ builds your stub and runs its tests (\"2/7\" means two test cases pass). Open the stub, write the code, ▶ again. Shift+F7 runs just the TEST_CASE your cursor is in. ☼ peeks at the solution, if you must.",
        actions: &[("Tests sidebar", "test.show", ""), ("P01 Text Statistics", "guides.open", "P01 Text Statistics")],
    },
    Step {
        id: "debug",
        title: "Step through it in gdb",
        body: "Put the cursor on a line and press Ctrl+Shift+D: it builds that program (a CMake target, or a lone .c / .cpp file) and starts gdb stopped there, with LeakSanitizer switched off the way note 4.03 explains. n, s, p x, bt, c. Build → Run under Valgrind is the other half of note 4.03.",
        actions: &[("Note 4.03: gdb", "guides.open", "4.03 Debugging with gdb")],
    },
    Step {
        id: "lint",
        title: "Ask two analyzers",
        body: "Ctrl+Shift+K runs clang-tidy on the file, Ctrl+Shift+U runs cppcheck (note 4.04). Try both on examples/16_static_analysis_demo.cpp: same bug, two vantage points.",
        actions: &[("Note 4.04", "guides.open", "4.04 Static Analysis - clang-tidy and cppcheck")],
    },
    Step {
        id: "judge",
        title: "Judge a competitive-programming solution",
        body: "F8 opens the judge for the file you're in. Paste a problem's sample input and output, F8 again: AC, WA, TLE or RE per case, timed, compiled with -O2 like Codeforces. \"New problem...\" starts from cp/template.cpp.",
        actions: &[("Open the judge", "judge.open", ""), ("New problem...", "judge.new", "")],
    },
    Step {
        id: "git",
        title: "Checkpoints, and git",
        body: "The Checkpoint button saves everything as it is now; Git → Go back returns to any checkpoint (saving the present first, so nothing is lost). F6 shows git itself: stage files or single hunks, write a subject line, Ctrl+Enter commits. Learn → Project journal keeps a few lines a day next to the code.",
        actions: &[("Save a checkpoint", "git.checkpoint", ""), ("Git", "git.show", ""), ("Journal", "journal.open", "")],
    },
    Step {
        id: "revise",
        title: "Revise",
        body: "Flashcards from the vault: every check-yourself question, every \"Why this matters\", and the cheat-sheet tables. Space shows the answer, 1/2/3 grades it; the ones you miss come back first.",
        actions: &[("Revise", "revise.open", "")],
    },
    Step {
        id: "irc",
        title: "Say hello on IRC",
        body: "Settings → IRC: your nick, and a SASL login once you've registered it with NickServ (the password goes in the keyring). #c++-basic on Libera.Chat is the channel for learners. Lurk first; paste code with a paste site, not into the channel.",
        actions: &[("IRC", "irc.open", "")],
    },
    Step {
        id: "dos",
        title: "Optional: the DOS retro track",
        body: "Note 0.4. With Open Watcom and DOSBox-X installed, open dos/hello.cpp and use Tools → DOS retro track → compile and run: C++ the way it looked on a 1991 PC.",
        actions: &[("Note 0.4", "guides.open", "0.4 DOSBox-X and Open Watcom - The DOS Retro Track")],
    },
    Step {
        id: "music",
        title: "Music while you work",
        body: "Tools → Music opens YouTube Music's own player in its own window. It keeps playing while you work; your keyboard's media keys work.",
        actions: &[("Music", "music.open", "")],
    },
];
