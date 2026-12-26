//! C, C++ and Rust side by side: the same job three ways, with what's
//! different and why. Each opens in the sandbox to try.

use web_sys::{ScrollIntoViewOptions, ScrollLogicalPosition};

use crate::app::{self, Tab};
use crate::compare_data::JOBS;
use crate::dom::{El, button, div, el, link_to, p, span};

pub fn init() {
    app::command("learn.compare", "C, C++ and Rust, side by side", &[], false, || async {
        app::open_tab(Tab { id: "compare", kind: "compare", title: "C, C++, Rust", again: Some("learn.compare") }, |tab| tab.add(page()), || {});
        Ok(())
    });
}

fn page() -> El {
    let (nav, page) = (el("ol").class("cmp-nav"), div("page compare"));
    page.add((
        el("h1").kid("The same thing in C, C++ and Rust"),
        p("C++ grew out of C: almost every C program idea has a C++ way that hands the bookkeeping to the language. Rust goes one step further and checks the bookkeeping while compiling. Knowing all three tells you what that bookkeeping is.").class("muted"),
        &nav,
    ));
    for (i, job) in JOBS.iter().enumerate() {
        let section = el("section").class("cmp-pair").attr("id", &format!("cmp-{i}")).kid((
            el("h2").kid(job.title),
            p(job.note),
            el("p").kid((el("strong").kid("Rust: "), job.rust_note)),
            div("cmp-grid").kid((side("c", job.c), side("cpp", job.cpp), side("rust", job.rust))),
        ));
        let there = section.clone();
        nav.add(el("li").kid(link_to(job.title, move || {
            let to = ScrollIntoViewOptions::new();
            to.set_block(ScrollLogicalPosition::Start);
            there.scroll_into_view_with_scroll_into_view_options(&to);
        })));
        page.add(section);
    }
    page
}

fn side(lang: &'static str, code: &'static str) -> El {
    let name = match lang {
        "c" => "C",
        "cpp" => "C++",
        _ => "Rust",
    };
    div("cmp-side").kid((
        div("code-tools").kid((span("code-lang", name), button("", "Try in sandbox").click(move || app::sandbox_with(code, lang)))),
        el("pre").class("cmp-code").html(&app::highlight(code, lang)),
    ))
}
