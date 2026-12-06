//! `find2` of the program itself, on the texts `check.py` gives it.
#[path = "../fzf/src/scan.rs"]
mod scan;

fn main() {
    for line in std::io::stdin().lines() {
        match scan::find2(line.expect("a line").as_bytes(), b'a', b'A') {
            Some(i) => println!("{i}"),
            None => println!("-"),
        }
    }
}
