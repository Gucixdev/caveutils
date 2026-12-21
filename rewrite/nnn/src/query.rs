//! The fzf way of asking, for the filter in its `fzf` mode: terms apart by a space must all hold, `|` between two terms
//! makes either enough. A plain term is letters in order, `'x` a part of the name, `^x` its start, `x$` its end,
//! `!x` that none of these holds. What fzf has no word for is asked with a field: `size>1M`, `age<7d`, `lines>300`,
//! `type:dir`. A term that is not finished (`size>`, `!`) keeps everything, so nothing vanishes while it is typed.

use crate::entry::{self, Entry};
use crate::filter::{Compare, letters, number, operator, places, score};

enum Test {
    Anything,
    Fuzzy(Vec<char>),
    Part(Vec<char>),
    /// The start of the name; with `true` the whole name (`^x$`).
    Start(Vec<char>, bool),
    End(Vec<char>),
    Size(Compare, u64),
    /// How many seconds ago it was changed.
    Age(Compare, u64),
    Lines(Compare, u64),
    /// `d`, `f` or `l`.
    Type(char),
}

struct Term {
    test: Test,
    negated: bool,
}

pub struct Query {
    /// Every group must hold; a group holds when one of its terms does.
    groups: Vec<Vec<Term>>,
    exact_case: bool,
    now: i64,
}

/// A size as `100`, `4k`, `1.5M` or `2G`, in bytes (1024 to a K).
fn bytes(text: &str) -> Option<u64> {
    let (digits, multiple) = match text.as_bytes().last()? {
        b'k' | b'K' => (&text[..text.len() - 1], 1u64 << 10),
        b'm' | b'M' => (&text[..text.len() - 1], 1 << 20),
        b'g' | b'G' => (&text[..text.len() - 1], 1 << 30),
        b't' | b'T' => (&text[..text.len() - 1], 1 << 40),
        _ => (text, 1),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.len() + fraction.len() == 0 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fraction = &fraction[..fraction.len().min(6)];
    let part = if fraction.is_empty() { 0 } else { fraction.parse::<u64>().ok()? * multiple / 10u64.pow(fraction.len() as u32) };
    let whole = if whole.is_empty() { 0 } else { whole.parse::<u64>().ok()? };
    whole.checked_mul(multiple)?.checked_add(part)
}

/// A time as `90s`, `5m`, `2h`, `7d` or `3w`, in seconds; a number alone is days.
fn seconds(text: &str) -> Option<u64> {
    let (digits, multiple) = match text.as_bytes().last()? {
        b's' => (&text[..text.len() - 1], 1),
        b'm' => (&text[..text.len() - 1], 60),
        b'h' => (&text[..text.len() - 1], 3600),
        b'd' => (&text[..text.len() - 1], 86_400),
        b'w' => (&text[..text.len() - 1], 604_800),
        _ => (text, 86_400),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(multiple)
}

/// `size>1M` and the like: the field, then the comparison and the value. None when the text is no field; Some(None)
/// when it is one that is not finished.
fn field(text: &str) -> Option<Option<Test>> {
    if let Some(kind) = text.strip_prefix("type:") {
        return Some(kind.chars().next().filter(|c| matches!(c, 'd' | 'f' | 'l')).map(Test::Type));
    }
    for (name, make, value) in [
        ("size", Test::Size as fn(Compare, u64) -> Test, bytes as fn(&str) -> Option<u64>),
        ("age", Test::Age, seconds),
        ("lines", Test::Lines, number),
    ] {
        let Some(rest) = text.strip_prefix(name) else { continue };
        let Some((compare, rest)) = operator(rest) else { continue };
        return Some(value(rest).map(|n| make(compare, n)));
    }
    None
}

impl Term {
    fn new(word: &str, exact_case: bool) -> Term {
        let (negated, word) = word.strip_prefix('!').map_or((false, word), |rest| (true, rest));
        let as_letters = |text: &str| letters(text, exact_case);
        let test = if let Some(found) = field(word) {
            found.unwrap_or(Test::Anything)
        } else if let Some(rest) = word.strip_prefix('\'') {
            Test::Part(as_letters(rest))
        } else if let Some(rest) = word.strip_prefix('^') {
            match rest.strip_suffix('$') {
                Some(whole) if !whole.is_empty() => Test::Start(as_letters(whole), true),
                _ => Test::Start(as_letters(rest), false),
            }
        } else if let Some(rest) = word.strip_suffix('$') {
            Test::End(as_letters(rest))
        } else {
            Test::Fuzzy(as_letters(word))
        };
        let empty = matches!(&test, Test::Fuzzy(w) | Test::Part(w) | Test::Start(w, _) | Test::End(w) if w.is_empty());
        if empty { Term { test: Test::Anything, negated: false } } else { Term { test, negated } }
    }

    /// `name` is the name of `entry`, lower-cased unless the case counts.
    fn holds(&self, entry: &Entry, name: &[char], now: i64, lines: &mut impl FnMut(&Entry) -> Option<u64>) -> bool {
        let found = match &self.test {
            Test::Anything => true,
            Test::Fuzzy(wanted) => places(wanted, name).len() == wanted.len(),
            Test::Part(wanted) => find(name, wanted).is_some(),
            Test::Start(wanted, whole) => if *whole { name == wanted.as_slice() } else { name.starts_with(wanted) },
            Test::End(wanted) => name.ends_with(wanted),
            Test::Size(compare, wanted) => entry.kind() == entry::FILE && compare.holds(entry.size, *wanted),
            Test::Age(compare, wanted) => compare.holds((now - entry.modified).max(0) as u64, *wanted),
            Test::Lines(compare, wanted) => lines(entry).is_some_and(|n| compare.holds(n, *wanted)),
            Test::Type(kind) => match kind {
                'd' => entry.enterable,
                'l' => entry.kind() == entry::LINK,
                _ => entry.kind() == entry::FILE,
            },
        };
        found != self.negated
    }
}

fn find(name: &[char], wanted: &[char]) -> Option<usize> {
    if wanted.is_empty() {
        return Some(0);
    }
    name.windows(wanted.len()).position(|w| w == wanted)
}

impl Query {
    pub fn new(text: &str, exact_case: bool, now: i64) -> Query {
        let mut groups: Vec<Vec<Term>> = Vec::new();
        let mut either = false;
        for word in text.split(' ').filter(|w| !w.is_empty()) {
            if word == "|" {
                either = !groups.is_empty();
                continue;
            }
            let term = Term::new(word, exact_case);
            match groups.last_mut() {
                Some(group) if either => group.push(term),
                _ => groups.push(vec![term]),
            }
            either = false;
        }
        Query { groups, exact_case, now }
    }

    pub fn keeps(&self, entry: &Entry, lines: &mut impl FnMut(&Entry) -> Option<u64>) -> bool {
        let name = letters(&entry.name.to_string_lossy(), self.exact_case);
        self.groups.iter().all(|group| group.iter().any(|term| term.holds(entry, &name, self.now, lines)))
    }

    /// Whether the list is put in an order by how well the letters fit.
    pub fn ranks(&self) -> bool {
        self.groups.iter().flatten().any(|t| matches!(&t.test, Test::Fuzzy(_)) && !t.negated)
    }

    /// The lower the better: the sum of the fuzzy terms that are asked for.
    pub fn score(&self, entry: &Entry) -> u64 {
        let name = letters(&entry.name.to_string_lossy(), self.exact_case);
        self.groups
            .iter()
            .flatten()
            .filter(|t| !t.negated)
            .map(|t| match &t.test {
                Test::Fuzzy(wanted) => score(wanted, &name),
                _ => 0,
            })
            .fold(0u64, u64::saturating_add)
    }

    /// Which characters of `name` the terms that are asked for matched.
    pub fn marks(&self, name: &str) -> Vec<bool> {
        let chars = letters(name, self.exact_case);
        let mut marks = vec![false; chars.len()];
        for term in self.groups.iter().flatten().filter(|t| !t.negated) {
            match &term.test {
                Test::Fuzzy(wanted) if places(wanted, &chars).len() == wanted.len() => places(wanted, &chars).into_iter().for_each(|at| marks[at] = true),
                Test::Part(wanted) => {
                    if let Some(at) = find(&chars, wanted) {
                        marks[at..at + wanted.len()].fill(true);
                    }
                }
                Test::Start(wanted, _) if chars.starts_with(wanted) => marks[..wanted.len()].fill(true),
                Test::End(wanted) if chars.ends_with(wanted) => {
                    let from = chars.len() - wanted.len();
                    marks[from..].fill(true);
                }
                _ => {}
            }
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Entry {
        entry::named(name, false)
    }

    fn kept(text: &str, names: &[&str]) -> Vec<String> {
        let query = Query::new(text, false, 1_000_000);
        names.iter().filter(|n| query.keeps(&named(n), &mut |_| None)).map(|n| n.to_string()).collect()
    }

    #[test]
    fn terms_are_all_needed_and_a_bar_makes_either_enough() {
        let names = ["main.rs", "main.c", "mod.rs", "README"];
        assert_eq!(kept("main rs", &names), ["main.rs"]);
        assert_eq!(kept("mn | rd", &names), ["main.rs", "main.c", "README"]);
        assert_eq!(kept("rs | c main", &names), ["main.rs", "main.c"]);
        assert_eq!(kept("| rs", &names), ["main.rs", "mod.rs"]);
    }

    #[test]
    fn exact_start_end_and_not() {
        let names = ["main.rs", "domain.rs", "rsync", "a_b"];
        assert_eq!(kept("'main", &names), ["main.rs", "domain.rs"]);
        assert_eq!(kept("^main", &names), ["main.rs"]);
        assert_eq!(kept("^rs", &names), ["rsync"]);
        assert_eq!(kept("rs$", &names), ["main.rs", "domain.rs"]);
        assert_eq!(kept("^rsync$", &names), ["rsync"]);
        assert_eq!(kept("^rs$", &names), Vec::<String>::new());
        assert_eq!(kept("rs !main", &names), ["rsync"], "domain has the letters of main too");
        assert_eq!(kept("rs !^main", &names), ["domain.rs", "rsync"]);
        assert_eq!(kept("!^main", &names), ["domain.rs", "rsync", "a_b"]);
        assert_eq!(kept("'a-b", &names), Vec::<String>::new());
    }

    #[test]
    fn unfinished_terms_keep_everything() {
        let names = ["a", "b"];
        for text in ["", " ", "!", "'", "^", "$", "size>", "age<", "lines>", "type:", "size>k", "|"] {
            assert_eq!(kept(text, &names), names, "{text:?}");
        }
    }

    #[test]
    fn sizes_ages_lines_and_types() {
        assert_eq!(bytes("1.5k"), Some(1536));
        assert_eq!(bytes("2G"), Some(2 << 30));
        assert_eq!(bytes("k"), None);
        assert_eq!(seconds("2h"), Some(7200));
        assert_eq!(seconds("3"), Some(259_200));
        assert_eq!(seconds("h"), None);
        let mut big = named("big");
        (big.mode, big.size, big.modified) = (entry::FILE, 5000, 1_000_000 - 3600);
        let mut dir = named("dir");
        (dir.mode, dir.enterable) = (entry::DIRECTORY, true);
        let holds = |text: &str, e: &Entry| Query::new(text, false, 1_000_000).keeps(e, &mut |_| Some(42));
        assert!(holds("size>4k", &big) && !holds("size>5k", &big) && holds("size<=5000", &big));
        assert!(!holds("size>0", &dir), "a directory has no size to compare");
        assert!(holds("age<2h", &big) && !holds("age<30m", &big) && holds("age>=1h", &big));
        assert!(holds("lines=42", &big) && !holds("lines>42", &big));
        assert!(holds("type:dir", &dir) && !holds("type:file", &dir) && holds("type:f", &big) && holds("!type:d", &big));
        assert!(holds("big size>1k !type:l", &big));
    }

    #[test]
    fn marks_and_ranking() {
        let marks = |text: &str, name: &str| -> String { Query::new(text, false, 0).marks(name).iter().map(|&m| if m { '^' } else { '.' }).collect() };
        assert_eq!(marks("mn", "main"), "^..^");
        assert_eq!(marks("'ai", "main"), ".^^.");
        assert_eq!(marks("^ma", "main"), "^^..");
        assert_eq!(marks("in$", "main"), "..^^");
        assert_eq!(marks("!a", "main"), "....");
        let query = Query::new("ad", false, 0);
        assert!(query.ranks() && query.score(&named("Bad")) < query.score(&named("a_big_dog")));
        assert!(!Query::new("'ad !x", false, 0).ranks());
    }
}
