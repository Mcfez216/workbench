//! Makes MHDE's page from page/: compiles it to WebAssembly and adds the few
//! lines the browser needs to load it.
//!
//!   cargo run --release --manifest-path make/Cargo.toml [-- FOLDER]
//!
//! FOLDER (web/dist/page) gets page.js and page_bg.wasm. Exit code 3: this
//! Rust can't make WebAssembly here (OpenBSD's own packages can't).

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const TARGET: &str = "wasm32-unknown-unknown";

/// Whether Rust's library for WebAssembly is here. rustup can fetch it.
fn can_compile(page: &Path) -> bool {
    let there = || {
        let out = Command::new("rustc").args(["--print", "target-libdir", "--target", TARGET]).current_dir(page).output();
        out.is_ok_and(|o| o.status.success() && Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir())
    };
    if there() {
        return true;
    }
    println!("Fetching Rust's library for WebAssembly...");
    let added = Command::new("rustup").args(["target", "add", TARGET]).current_dir(page).status();
    added.is_ok_and(|s| s.success()) && there()
}

fn make(root: &Path, to: &Path) -> Result<ExitCode, String> {
    let page = root.join("page");
    if !can_compile(&page) {
        eprintln!("This Rust has no {TARGET} library (with rustup: rustup target add {TARGET})");
        return Ok(ExitCode::from(3));
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    // in page/target whatever else is being built, so that it's found again
    let status = Command::new(cargo)
        .args(["build", "--release", "--lib", "--target", TARGET, "--target-dir"])
        .arg(page.join("target"))
        .current_dir(&page)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err("the page didn't compile (see above)".into());
    }
    let program = page.join("target").join(TARGET).join("release").join("mhde_page.wasm");
    // nothing changed: nothing to do
    let made = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    if ["page.js", "page_bg.wasm"].iter().all(|f| made(&to.join(f)).is_some_and(|t| Some(t) > made(&program))) {
        return Ok(ExitCode::SUCCESS);
    }
    let mut bindgen = wasm_bindgen_cli_support::Bindgen::new();
    bindgen.input_path(program).web(true).map_err(|e| e.to_string())?.out_name("page").typescript(false).omit_default_module_path(false);
    bindgen.generate(to).map_err(|e| format!("{e:#}"))?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("make/ is in MHDE's folder").to_path_buf();
    let to = std::env::args_os().nth(1).map_or_else(|| root.join("web").join("dist").join("page"), PathBuf::from);
    make(&root, &to).unwrap_or_else(|e| {
        eprintln!("{e}");
        ExitCode::FAILURE
    })
}
