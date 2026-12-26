//! The same job in C, C++ and Rust, with what's different and why.

pub struct Job {
    pub title: &'static str,
    pub note: &'static str,
    pub rust_note: &'static str,
    pub c: &'static str,
    pub cpp: &'static str,
    pub rust: &'static str,
}

#[rustfmt::skip]
pub const JOBS: &[Job] = &[
    Job {
        title: "Hello and reading input",
        note: "C has printf/scanf, which trust you to match the format to the types. C++ streams pick the conversion from the type, so a mismatch is a compile error, not a crash.",
        rust_note: "Rust reads input as text and parses it: parse() gives a Result, so a bad number is something you have to handle, not garbage in a variable.",
        c: r#"#include <stdio.h>

int main(void) {
    char name[64];
    int age;
    if (scanf("%63s %d", name, &age) != 2) return 1;
    printf("%s is %d\n", name, age);
    return 0;
}
"#,
        cpp: r#"#include <iostream>
#include <string>

int main() {
    std::string name;
    int age;
    if (!(std::cin >> name >> age)) return 1;
    std::cout << name << " is " << age << '\n';
    return 0;
}
"#,
        rust: r#"use std::io::Read;

fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).expect("couldn't read input");
    let mut words = input.split_whitespace();
    let (Some(name), Some(age)) = (words.next(), words.next()) else { std::process::exit(1) };
    let Ok(age) = age.parse::<u32>() else { std::process::exit(1) }; // a bad number is an Err, not garbage
    println!("{name} is {age}");
}
"#,
    },
    Job {
        title: "Strings",
        note: "A C string is a char array ending in '\\0': you decide its size and must never write past it. std::string grows by itself and knows its length (size() is instant; strlen walks the whole string).",
        rust_note: "A Rust String owns UTF-8 text and grows like std::string. len() counts bytes; chars() gives letters, and slicing in the middle of a letter is a panic, not corrupted text.",
        c: r#"#include <stdio.h>
#include <string.h>

int main(void) {
    char full[32];
    snprintf(full, sizeof full, "%s %s", "Ada", "Lovelace");   /* bounded */
    printf("%s has %zu letters\n", full, strlen(full));
    return 0;
}
"#,
        cpp: r#"#include <iostream>
#include <string>

int main() {
    std::string full = std::string("Ada") + " " + "Lovelace";   // grows as needed
    std::cout << full << " has " << full.size() << " letters\n";
    return 0;
}
"#,
        rust: r#"fn main() {
    let full = format!("{} {}", "Ada", "Lovelace"); // a String: grows as needed
    // len() is bytes; chars().count() is letters (they differ for é)
    println!("{full} has {} letters", full.chars().count());
}
"#,
    },
    Job {
        title: "A list that grows",
        note: "In C you track the size and capacity yourself and call realloc (and check it). std::vector does exactly that inside, and frees the memory when it goes out of scope.",
        rust_note: "Vec is Rust's std::vector: it grows itself and frees itself. The difference: while you hold a reference into it, the borrow checker won't let you push, which is how C++'s dangling iterators are ruled out.",
        c: r#"#include <stdio.h>
#include <stdlib.h>

int main(void) {
    size_t n = 0, cap = 2;
    int *v = malloc(cap * sizeof *v);
    if (!v) return 1;
    for (int i = 1; i <= 5; ++i) {
        if (n == cap) {
            int *bigger = realloc(v, 2 * cap * sizeof *v);
            if (!bigger) { free(v); return 1; }
            v = bigger;
            cap *= 2;
        }
        v[n++] = i * i;
    }
    for (size_t i = 0; i < n; ++i) printf("%d ", v[i]);
    printf("\n");
    free(v);
    return 0;
}
"#,
        cpp: r#"#include <iostream>
#include <vector>

int main() {
    std::vector<int> v;
    for (int i = 1; i <= 5; ++i) v.push_back(i * i);   // grows itself
    for (int x : v) std::cout << x << ' ';
    std::cout << '\n';
    return 0;   // v frees its memory here
}
"#,
        rust: r#"fn main() {
    let mut v = Vec::new();
    for i in 1..=5 {
        v.push(i * i); // grows itself
    }
    for x in &v {
        print!("{x} ");
    }
    println!();
} // v frees its memory here
"#,
    },
    Job {
        title: "Grouping data: struct and class",
        note: "Both group fields. A C++ class adds functions that belong to it and private data only those functions can change, so the object can't get into an invalid state (here: a negative balance).",
        rust_note: "Rust's privacy is per module: a struct's fields are private unless pub, so only the module's own functions can break the rule. Here the borrow checker also refused my first version: using a.owner while a.withdraw changed a.",
        c: r#"#include <stdio.h>

struct Account { char owner[32]; long balance; };

int withdraw(struct Account *a, long amount) {
    if (amount <= 0 || amount > a->balance) return -1;
    a->balance -= amount;
    return 0;
}

int main(void) {
    struct Account a = { "Ada", 100 };
    a.balance = -5;   /* nothing stops this */
    printf("%d\n", withdraw(&a, 10));
    return 0;
}
"#,
        cpp: r#"#include <iostream>
#include <string>

class Account {
public:
    explicit Account(std::string owner) : owner_(std::move(owner)) {}
    bool withdraw(long amount) {
        if (amount <= 0 || amount > balance_) return false;
        balance_ -= amount;
        return true;
    }
    long balance() const { return balance_; }
private:
    std::string owner_;
    long balance_ = 100;   // only the member functions can change it
};

int main() {
    Account a("Ada");
    std::cout << a.withdraw(10) << ' ' << a.balance() << '\n';
    return 0;
}
"#,
        rust: r#"mod bank {
    pub struct Account {
        pub owner: String,
        balance: i64, // private: only this module can change it
    }

    impl Account {
        pub fn new(owner: &str) -> Self {
            Account { owner: owner.to_string(), balance: 100 }
        }
        pub fn withdraw(&mut self, amount: i64) -> bool {
            if amount <= 0 || amount > self.balance {
                return false;
            }
            self.balance -= amount;
            true
        }
        pub fn balance(&self) -> i64 {
            self.balance
        }
    }
}

fn main() {
    let mut a = bank::Account::new("Ada");
    // a.balance = -5;   would not compile: the field is private
    let ok = a.withdraw(10);
    println!("{} {ok} {}", a.owner, a.balance());
}
"#,
    },
    Job {
        title: "Who frees it?",
        note: "In C every malloc needs exactly one free, on every path out (an early return is the classic leak). In C++ the owner (unique_ptr, a container) frees it in its destructor, whichever way the scope ends: RAII.",
        rust_note: "Every value has exactly one owner, freed when the owner goes: no free() to forget and no destructor to write. Box is unique_ptr; there's no way to use it after it's freed.",
        c: r#"#include <stdio.h>
#include <stdlib.h>

int work(int fail) {
    int *buf = malloc(100 * sizeof *buf);
    if (!buf) return -1;
    if (fail) { free(buf); return -1; }   /* forget this free: a leak */
    buf[0] = 42;
    printf("%d\n", buf[0]);
    free(buf);
    return 0;
}

int main(void) { work(0); work(1); return 0; }
"#,
        cpp: r#"#include <iostream>
#include <memory>

int work(bool fail) {
    auto buf = std::make_unique<int[]>(100);
    if (fail) return -1;   // freed anyway
    buf[0] = 42;
    std::cout << buf[0] << '\n';
    return 0;              // and here
}

int main() { work(false); work(true); return 0; }
"#,
        rust: r#"struct Image {
    pixels: Vec<u8>,
}

fn load(ok: bool) -> Option<Image> {
    let img = Box::new(Image { pixels: vec![0; 1024] }); // on the heap
    if !ok {
        return None; // img is freed here: no leak
    }
    Some(*img)
}

fn main() {
    if let Some(img) = load(true) {
        println!("{} bytes", img.pixels.len());
    } // freed here, exactly once
    let _ = load(false);
}
"#,
    },
    Job {
        title: "When something goes wrong",
        note: "C returns an error code and you must check it everywhere. C++ can do the same, return std::optional (a value or nothing), or throw an exception that can't be silently ignored.",
        rust_note: "Result is in the return type, so you can't use the value without facing the error; ? passes it up in one character. No exceptions: every place that can fail is visible.",
        c: r#"#include <errno.h>
#include <stdio.h>
#include <stdlib.h>

/* 0 on success, -1 if s isn't a whole number */
int parse_int(const char *s, long *out) {
    char *end;
    errno = 0;
    long v = strtol(s, &end, 10);
    if (errno || end == s || *end != '\0') return -1;
    *out = v;
    return 0;
}

int main(void) {
    long v;
    if (parse_int("42", &v) == 0) printf("%ld\n", v);
    if (parse_int("4x2", &v) != 0) printf("not a number\n");
    return 0;
}
"#,
        cpp: r#"#include <charconv>
#include <iostream>
#include <optional>
#include <string_view>

std::optional<long> parse_int(std::string_view s) {
    long v;
    auto [end, ec] = std::from_chars(s.data(), s.data() + s.size(), v);
    if (ec != std::errc() || end != s.data() + s.size()) return std::nullopt;
    return v;
}

int main() {
    if (auto v = parse_int("42")) std::cout << *v << '\n';
    if (!parse_int("4x2")) std::cout << "not a number\n";
    return 0;
}
"#,
        rust: r#"use std::fs;

// Result: the caller can't use the value without dealing with the error
fn first_line(path: &str) -> Result<String, std::io::Error> {
    let text = fs::read_to_string(path)?; // ? passes the error up
    Ok(text.lines().next().unwrap_or("").to_string())
}

fn main() {
    match first_line("/etc/hostname") {
        Ok(line) => println!("{line}"),
        Err(e) => eprintln!("couldn't read it: {e}"),
    }
}
"#,
    },
    Job {
        title: "Code for any type",
        note: "C gets generic code with void* and a size (as qsort does), checked by nobody, or with macros. C++ templates write a version for each type you use, checked by the compiler.",
        rust_note: "Generics like C++ templates, but the bounds (T: PartialOrd + Copy) say up front what T must do, so a mistake is reported at the function, in one line, not deep inside the template.",
        c: r#"#include <stdio.h>
#include <string.h>

/* swap any two objects of the same size */
void swap_any(void *a, void *b, size_t size) {
    unsigned char tmp[64];
    if (size > sizeof tmp) return;
    memcpy(tmp, a, size); memcpy(a, b, size); memcpy(b, tmp, size);
}

int main(void) {
    int x = 1, y = 2;
    swap_any(&x, &y, sizeof x);
    printf("%d %d\n", x, y);
    return 0;
}
"#,
        cpp: r#"#include <iostream>
#include <string>

template <class T>
void swap_any(T& a, T& b) { T tmp = a; a = b; b = tmp; }   // (std::swap does this)

int main() {
    int x = 1, y = 2;
    std::string s = "a", t = "b";
    swap_any(x, y);
    swap_any(s, t);
    std::cout << x << y << s << t << '\n';
    return 0;
}
"#,
        rust: r#"// T: PartialOrd + Copy says what the code needs; the compiler checks every use
fn largest<T: PartialOrd + Copy>(v: &[T]) -> Option<T> {
    let mut best = *v.first()?;
    for &x in v {
        if x > best {
            best = x;
        }
    }
    Some(best)
}

fn main() {
    println!("{:?} {:?}", largest(&[3, 9, 2]), largest(&[1.5, 0.5]));
    println!("{:?}", largest::<i32>(&[]));
}
"#,
    },
    Job {
        title: "Sorting",
        note: "qsort calls a comparison through a function pointer with void* arguments; std::sort takes a lambda the compiler can inline, and knows the element type.",
        rust_note: "sort() knows the element type like std::sort, and is stable (equal items keep their order). sort_by_key takes a closure; f64 needs sort_by with partial_cmp, because NaN has no order.",
        c: r#"#include <stdio.h>
#include <stdlib.h>

static int desc(const void *a, const void *b) {
    int x = *(const int *)a, y = *(const int *)b;
    return (x < y) - (x > y);
}

int main(void) {
    int v[] = {3, 1, 4, 1, 5};
    qsort(v, 5, sizeof v[0], desc);
    for (int i = 0; i < 5; ++i) printf("%d ", v[i]);
    printf("\n");
    return 0;
}
"#,
        cpp: r#"#include <algorithm>
#include <iostream>
#include <vector>

int main() {
    std::vector<int> v{3, 1, 4, 1, 5};
    std::sort(v.begin(), v.end(), [](int a, int b) { return a > b; });
    for (int x : v) std::cout << x << ' ';
    std::cout << '\n';
    return 0;
}
"#,
        rust: r#"fn main() {
    let mut v = vec![5, 3, 9, 1];
    v.sort(); // the element type is known: no casts, no function pointers
    let mut people = vec![("Ada", 36), ("Linus", 21)];
    people.sort_by_key(|&(_, age)| age); // a closure, which the compiler can inline
    println!("{v:?} {people:?}");
}
"#,
    },
];
