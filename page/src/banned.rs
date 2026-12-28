//! Functions that can't be used safely with untrusted input (or at all): the
//! editor underlines them in C and C++, with why and what to use instead.
//! Settings → Editor turns it off.

pub const BANNED: [(&str, &str); 14] = [
    ("gets", "Reads a line with no limit: any long line overflows the buffer. Removed from C11. Use fgets(buf, sizeof buf, stdin)."),
    ("strcpy", "Copies without knowing the destination's size. Use snprintf(dst, sizeof dst, \"%s\", src)."),
    ("strcat", "Appends without knowing the destination's size. Build the string with snprintf."),
    ("sprintf", "Formats into a buffer with no limit. Use snprintf(buf, sizeof buf, ...)."),
    ("vsprintf", "Like sprintf: no limit. Use vsnprintf."),
    ("strncpy", "Leaves the result unterminated when the source is long. Use snprintf."),
    ("strtok", "Keeps hidden state and writes into its input. strtok_r, or parse by hand."),
    ("atoi", "Can't report errors (0 for \"0\" and for \"hello\") and overflow is undefined. Use strtol and check it."),
    ("atol", "Can't report errors. Use strtol."),
    ("system", "Runs a whole shell command line: any user text in it can run other commands. Avoid, or never pass input to it."),
    ("alloca", "Allocates on the stack with no failure check: a big size overflows the stack."),
    ("tmpnam", "Another program can create the file between getting the name and opening it. Use mkstemp."),
    ("mktemp", "Same race as tmpnam. Use mkstemp."),
    ("rand", "Predictable: fine for games, never for passwords, tokens or keys. Use getrandom() / /dev/urandom."),
];

pub fn why(name: &str) -> Option<&'static str> {
    BANNED.iter().find(|b| b.0 == name).map(|b| b.1)
}
