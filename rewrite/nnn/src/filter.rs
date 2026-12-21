//! The filter typed after `/`: which names it keeps, in which order, and which characters of a name it matched. A part
//! of the name, letters in order or a regular expression, or `>`, `<` and `cloc` on the lines of a file, as in `nnn.c`.

use std::ffi::{CStr, CString};

use crate::entry::{self, Entry};
use crate::query::Query;
use crate::sys;

/// As many characters as the prompt takes.
const LONGEST: usize = 46;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Mode {
    #[default]
    Text,
    Fuzzy,
    Regex,
    /// As fzf asks: see `query`.
    Fzf,
}

#[derive(Clone, Default)]
pub struct Filter {
    pub mode: Mode,
    pub exact_case: bool,
    pub text: String,
    /// What was cleared last, for `^L` to bring back.
    previous: String,
}

impl Filter {
    pub fn prompt(&self) -> String {
        format!("{}{}", if self.mode == Mode::Regex { '\\' } else { '/' }, self.text)
    }

    /// The mode and the case, as said beside the prompt.
    pub fn described(&self) -> String {
        let mode = match self.mode {
            Mode::Text => "str",
            Mode::Fuzzy => "fzy",
            Mode::Regex => "reg",
            Mode::Fzf => "fzf",
        };
        format!("  {mode} [/], {} [:]", if self.exact_case { "noic" } else { "ic" })
    }

    pub fn next_mode(&mut self) {
        self.mode = match self.mode {
            Mode::Text => Mode::Fuzzy,
            Mode::Fuzzy => Mode::Regex,
            Mode::Regex => Mode::Fzf,
            Mode::Fzf => Mode::Text,
        };
    }

    pub fn full(&self) -> bool {
        self.text.chars().count() >= LONGEST
    }

    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.previous = std::mem::take(&mut self.text);
        }
    }

    /// Brings back what was cleared; false when there is nothing.
    pub fn restore(&mut self) -> bool {
        self.text = std::mem::take(&mut self.previous);
        !self.text.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Compare {
    Over,
    AtLeast,
    Under,
    AtMost,
    Exactly,
}

impl Compare {
    pub(crate) fn holds(self, lines: u64, wanted: u64) -> bool {
        match self {
            Compare::Over => lines > wanted,
            Compare::AtLeast => lines >= wanted,
            Compare::Under => lines < wanted,
            Compare::AtMost => lines <= wanted,
            Compare::Exactly => lines == wanted,
        }
    }
}

/// A number as `300`, `100k` or `1.5M`.
pub(crate) fn number(text: &str) -> Option<u64> {
    let (digits, multiple) = match text.as_bytes().last()? {
        b'k' | b'K' => (&text[..text.len() - 1], 1000),
        b'm' | b'M' => (&text[..text.len() - 1], 1_000_000),
        b'b' | b'B' => (&text[..text.len() - 1], 1_000_000_000),
        _ => (text, 1),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.len() + fraction.len() == 0 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    // a part of one line means nothing
    if !fraction.is_empty() && multiple == 1 {
        return None;
    }
    let fraction = &fraction[..fraction.len().min(9)];
    let part = if fraction.is_empty() { 0 } else { fraction.parse::<u64>().ok()? * multiple / 10u64.pow(fraction.len() as u32) };
    let whole = if whole.is_empty() { 0 } else { whole.parse::<u64>().ok()? };
    whole.checked_mul(multiple)?.checked_add(part)
}

/// The comparison at the start of `text` and what follows it: `>=`, `<=`, `=` (or `==`), `>`, `<`.
pub(crate) fn operator(text: &str) -> Option<(Compare, &str)> {
    let operators = [
        (">=", Compare::AtLeast),
        ("<=", Compare::AtMost),
        ("=", Compare::Exactly),
        (">", Compare::Over),
        ("<", Compare::Under),
    ];
    let (compare, rest) = operators.iter().find_map(|&(sign, c)| text.strip_prefix(sign).map(|r| (c, r)))?;
    Some((compare, if compare == Compare::Exactly { rest.strip_prefix('=').unwrap_or(rest) } else { rest }))
}

/// What a filter on the count of lines asks for: None when the text is a filter on names, Some(None) while the number
/// is still to be typed.
fn on_lines(text: &str) -> Option<Option<(Compare, u64)>> {
    let rest = match text.strip_prefix("cloc") {
        Some(rest) => rest.strip_prefix([':', ' ']).unwrap_or(rest),
        None if text.starts_with(['>', '<']) => text,
        None => return None,
    };
    let (compare, rest) = operator(rest).unwrap_or((Compare::AtLeast, rest));
    if rest.is_empty() {
        return Some(None);
    }
    number(rest).map(|n| Some((compare, n)))
}

/// Letters that stand for each other in a fuzzy filter.
fn plain(c: char) -> char {
    if matches!(c, ' ' | '_' | '-') { ' ' } else { c }
}

pub(crate) fn letters(text: &str, exact_case: bool) -> Vec<char> {
    text.chars().map(|c| if exact_case { c } else { sys::lower(c) }).collect()
}

/// Where the letters of `wanted` are in `name`, in order and each as early as it can be; fewer when not all are there.
pub(crate) fn places(wanted: &[char], name: &[char]) -> Vec<usize> {
    let mut found = Vec::with_capacity(wanted.len());
    for (at, &c) in name.iter().enumerate() {
        if wanted.get(found.len()).is_some_and(|&w| plain(w) == plain(c)) {
            found.push(at);
        }
    }
    found
}

/// How good a fuzzy match is; the lower the better. Letters close together, early and at the start of words count.
pub(crate) fn score(wanted: &[char], name: &[char]) -> u64 {
    let found = places(wanted, name);
    if wanted.is_empty() {
        return 0;
    }
    if found.len() < wanted.len() {
        return u64::MAX;
    }
    let (first, span) = (found[0], found[found.len() - 1] - found[0] + 1);
    let joined = found.windows(2).filter(|p| p[1] == p[0] + 1).count();
    let words = found.iter().filter(|&&at| at == 0 || plain(name[at - 1]) == ' ').count();
    (((span - wanted.len()) * 1000 + first * 100 + (span - joined) * 10) as u64).saturating_sub(words as u64 * 5)
}

/// Where the text is in the name.
fn position(name: &CStr, text: &CStr, exact_case: bool) -> Option<usize> {
    if !exact_case {
        return sys::find_any_case(name, text);
    }
    let (name, text) = (name.to_bytes(), text.to_bytes());
    if text.is_empty() {
        return Some(0);
    }
    name.windows(text.len()).position(|w| w == text)
}

/// A filter on names, ready to be asked about each.
enum Names {
    Part(CString, bool),
    Letters(Vec<char>, bool),
    Pattern(sys::Pattern),
}

impl Names {
    /// None for a pattern that is not one yet.
    fn new(filter: &Filter) -> Option<Names> {
        let text = || CString::new(filter.text.as_str()).ok();
        Some(match filter.mode {
            Mode::Text => Names::Part(text()?, filter.exact_case),
            Mode::Fuzzy => Names::Letters(letters(&filter.text, filter.exact_case), filter.exact_case),
            Mode::Regex => Names::Pattern(sys::Pattern::new(&text()?, filter.exact_case)?),
            // asked by `query`, before this is reached
            Mode::Fzf => return None,
        })
    }

    fn keeps(&self, name: &CStr) -> bool {
        match self {
            Names::Part(text, exact) => position(name, text, *exact).is_some(),
            Names::Letters(wanted, exact) => places(wanted, &letters(&name.to_string_lossy(), *exact)).len() == wanted.len(),
            Names::Pattern(pattern) => pattern.matches(name),
        }
    }
}

/// Moves what `keeps` says yes to to the front; returns how many.
fn gather(entries: &mut [Entry], mut keeps: impl FnMut(&Entry) -> bool) -> usize {
    let (mut kept, mut end) = (0, entries.len());
    while kept < end {
        if keeps(&entries[kept]) {
            kept += 1;
        } else {
            end -= 1;
            entries.swap(kept, end);
        }
    }
    kept
}

/// Moves what the filter keeps to the front of `entries` and orders it; returns how many. None when the filter cannot be
/// used yet: a pattern that does not compile, or a count of lines that nothing passes.
pub fn apply(filter: &Filter, entries: &mut [Entry], mut lines: impl FnMut(&Entry) -> Option<u64>) -> Option<usize> {
    if filter.mode == Mode::Fzf {
        let query = Query::new(&filter.text, filter.exact_case, sys::now());
        let kept = gather(entries, |e| query.keeps(e, &mut lines));
        entry::sort(&mut entries[..kept]);
        if query.ranks() {
            // stable: equals stay in the order of their names
            entries[..kept].sort_by_cached_key(|e| (!e.enterable, query.score(e)));
        }
        return Some(kept);
    }
    let Some(count) = on_lines(&filter.text) else {
        let names = Names::new(filter)?;
        let kept = gather(entries, |e| names.keeps(&e.name));
        entry::sort(&mut entries[..kept]);
        if filter.mode == Mode::Fuzzy && !filter.text.is_empty() {
            let wanted = letters(&filter.text, filter.exact_case);
            // stable: equals stay in the order of their names
            entries[..kept].sort_by_cached_key(|e| (!e.enterable, score(&wanted, &letters(&e.name.to_string_lossy(), filter.exact_case))));
        }
        return Some(kept);
    };
    let kept = match count {
        None => entries.len(),
        Some((compare, wanted)) => {
            let mut passes = |e: &Entry| lines(e).is_some_and(|n| compare.holds(n, wanted));
            // nothing passes: the list is left as it is, in its order
            if !entries.iter().any(&mut passes) {
                return None;
            }
            gather(entries, passes)
        }
    };
    entry::sort(&mut entries[..kept]);
    (kept > 0).then_some(kept)
}

/// Which characters of a name the filter matched: they are shown dim. None for a regular expression.
pub fn matched(filter: &Filter, name: &CStr) -> Vec<bool> {
    let (Ok(shown), false) = (name.to_str(), filter.text.is_empty()) else { return Vec::new() };
    let mut marks = vec![false; shown.chars().count()];
    match filter.mode {
        Mode::Regex => return Vec::new(),
        Mode::Fzf => return Query::new(&filter.text, filter.exact_case, 0).marks(shown),
        Mode::Fuzzy => {
            for at in places(&letters(&filter.text, filter.exact_case), &letters(shown, filter.exact_case)) {
                marks[at] = true;
            }
        }
        Mode::Text => {
            let found = CString::new(filter.text.as_str()).ok().and_then(|text| position(name, &text, filter.exact_case));
            if let Some(before) = found.and_then(|at| shown.get(..at)) {
                for mark in marks.iter_mut().skip(before.chars().count()).take(filter.text.chars().count()) {
                    *mark = true;
                }
            }
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(mode: Mode, text: &str) -> Filter {
        Filter { mode, text: text.into(), ..Filter::default() }
    }

    fn kept(filter: &Filter, names: &[&str]) -> Option<Vec<String>> {
        let mut entries: Vec<Entry> = names.iter().map(|n| entry::named(n, n.ends_with('d'))).collect();
        let n = apply(filter, &mut entries, |e| Some(e.name_bytes().len() as u64))?;
        Some(entries[..n].iter().map(|e| e.name.to_string_lossy().into_owned()).collect())
    }

    #[test]
    fn counts_of_lines() {
        assert_eq!(on_lines("abc"), None);
        assert_eq!(on_lines("clock"), None);
        assert_eq!(on_lines(">"), Some(None));
        assert_eq!(on_lines("cloc:"), Some(None));
        assert_eq!(on_lines(">100k"), Some(Some((Compare::Over, 100_000))));
        assert_eq!(on_lines("<=1.5M"), Some(Some((Compare::AtMost, 1_500_000))));
        assert_eq!(on_lines("cloc 2b"), Some(Some((Compare::AtLeast, 2_000_000_000))));
        assert_eq!(on_lines("cloc==42"), Some(Some((Compare::Exactly, 42))));
        assert_eq!(on_lines(">1.5"), None);
        assert_eq!(on_lines(">k"), None);
        assert_eq!(on_lines(">99999999999999999999"), None);
    }

    #[test]
    fn parts_letters_and_patterns() {
        let names = ["a_big_dog", "Bad", "abd", "x"];
        assert_eq!(kept(&filter(Mode::Text, "BD"), &names).expect("kept"), ["abd"]);
        assert_eq!(kept(&Filter { exact_case: true, ..filter(Mode::Text, "Ba") }, &names).expect("kept"), ["Bad"]);
        // letters close together before letters far apart
        assert_eq!(kept(&filter(Mode::Fuzzy, "ad"), &names).expect("kept"), ["Bad", "abd", "a_big_dog"]);
        assert_eq!(kept(&filter(Mode::Fuzzy, "a-b"), &names).expect("kept"), ["a_big_dog"]);
        assert_eq!(kept(&filter(Mode::Regex, "^[ab].d$"), &names).expect("kept"), ["Bad", "abd"]);
        assert_eq!(kept(&filter(Mode::Regex, "["), &names), None);
        assert_eq!(kept(&filter(Mode::Text, ">3"), &names).expect("kept"), ["a_big_dog"]);
        assert_eq!(kept(&filter(Mode::Text, ">30"), &names), None);
    }

    #[test]
    fn matched_characters() {
        let marks = |f: &Filter, name: &str| -> String {
            let name = CString::new(name).expect("a name");
            matched(f, &name).iter().map(|&m| if m { '^' } else { '.' }).collect()
        };
        assert_eq!(marks(&filter(Mode::Text, "ó"), "żółw"), ".^..");
        assert_eq!(marks(&filter(Mode::Text, "LW"), "żólw"), "..^^");
        assert_eq!(marks(&filter(Mode::Fuzzy, "żw"), "żółw"), "^..^");
        assert_eq!(marks(&filter(Mode::Regex, "w"), "w"), "");
        assert_eq!(marks(&filter(Mode::Text, "zz"), "abc"), "...");
    }

    #[test]
    fn clearing_and_bringing_back() {
        let mut f = filter(Mode::Text, "abc");
        f.clear();
        f.clear();
        assert!(f.restore() && f.text == "abc");
        f.clear();
        assert!(f.restore() && !f.restore());
    }
}
