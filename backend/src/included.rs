//! Files that are part of this program: what `build.rs` found.

include!(concat!(env!("OUT_DIR"), "/included.rs"));

pub fn file(list: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    list.iter().find(|(n, _)| *n == name).map(|(_, text)| *text)
}
