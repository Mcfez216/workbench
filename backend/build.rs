//! Makes the files in `new/` and `learn/tracks/` part of the program: a list
//! of (name, text) for each folder, so that adding a file is enough.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

fn main() -> io::Result<()> {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let mut code = String::new();
    for (list, folder) in [("NEW", "new"), ("TRACKS", "learn/tracks")] {
        println!("cargo:rerun-if-changed={folder}");
        let (top, mut files) = (root.join(folder), vec![]);
        files_in(&top, &mut files)?;
        files.sort();
        code += &format!("pub static {list}: &[(&str, &str)] = &[\n");
        for f in files {
            let name = f.strip_prefix(&top).unwrap().to_string_lossy().replace('\\', "/");
            code += &format!("    ({name:?}, include_str!({:?})),\n", f.to_string_lossy());
        }
        code += "];\n";
    }
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("included.rs"), code)
}

fn files_in(dir: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() { files_in(&p, found)? } else { found.push(p) }
    }
    Ok(())
}
