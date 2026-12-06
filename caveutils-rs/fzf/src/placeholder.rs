//! `{}` and its relatives in a command such as that of `--preview`: they stand for the line under the pointer, the
//! chosen lines, the matches, their fields and the query, quoted for the shell. Ported from `replacePlaceholder` of the
//! original.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ansi;
use crate::opts::{self, Delim, Field, Opts};
use crate::pattern;

/// A line a placeholder can stand for.
#[derive(Clone, Copy, Default)]
pub struct Item<'a> {
    /// Its number in the input, from 0; none for the line that stands in when there is no match.
    pub index: Option<usize>,
    pub line: &'a [u8],
}

pub struct Source<'a> {
    pub query: &'a str,
    pub prompt: &'a str,
    pub action: &'a str,
    pub current: &'a [Item<'a>],
    /// For `{+}`: the chosen lines, or the current one.
    pub selected: &'a [Item<'a>],
    /// For `{*}`: all the matches.
    pub matched: &'a [Item<'a>],
}

/// What the placeholders of a command ask for.
#[derive(Default, Clone, Copy)]
pub struct Wants {
    pub places: bool,
    pub selected: bool,
    pub matched: bool,
    /// Something that does not follow from the current line: the command runs again when the query changes.
    pub query: bool,
}

/// The length of the placeholder at the start of `s`, if one is there.
fn length(s: &[u8]) -> Option<usize> {
    if s.first() != Some(&b'{') {
        return None;
    }
    for word in [&b"{fzf:query}"[..], b"{fzf:action}", b"{fzf:prompt}"] {
        if s.starts_with(word) {
            return Some(word.len());
        }
    }
    let closed = |i: usize| (s.get(i) == Some(&b'}')).then_some(i + 1);
    let run = |from: usize, set: fn(&u8) -> bool| from + s.get(from..).map_or(0, |rest| rest.iter().take_while(|b| set(b)).count());
    let range: fn(&u8) -> bool = |b| b.is_ascii_digit() || matches!(b, b',' | b'-' | b'.');
    // {}, {+}, {s1,3..}
    if let Some(n) = closed(run(run(1, |b| matches!(b, b'+' | b'*' | b's' | b'f' | b'r')), range)) {
        return Some(n);
    }
    // {q}, {q:1}, {q:s2..}
    if s.get(1) == Some(&b'q') {
        if s.get(2) != Some(&b':') {
            return closed(2);
        }
        let from = 3 + usize::from(s.get(3) == Some(&b's'));
        let to = run(from, range);
        return if to > from { closed(to) } else { None };
    }
    // {n}, {+n}, {fn}, {*nf}
    let mut i = 1 + usize::from(matches!(s.get(1), Some(b'+' | b'*')));
    i += usize::from(s.get(i) == Some(&b'f'));
    if s.get(i) != Some(&b'n') {
        return None;
    }
    i += 1;
    i += usize::from(s.get(i) == Some(&b'f'));
    closed(i)
}

/// Where the placeholders of a template are, and whether a backslash in front keeps one as it is.
fn places(template: &[u8]) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < template.len() {
        let escaped = template[i] == b'\\';
        let from = i + usize::from(escaped);
        match length(&template[from..]) {
            Some(n) => {
                out.push((i, from + n, escaped));
                i = from + n;
            }
            None => i += 1,
        }
    }
    out
}

#[derive(Default)]
struct Flags {
    matched: bool,
    selected: bool,
    keep_space: bool,
    number: bool,
    file: bool,
    raw: bool,
    query: bool,
}

/// A placeholder as its flags and what is left of it without them.
fn flags(place: &str) -> (Flags, String) {
    let mut f = Flags::default();
    let mut name = String::from("{");
    if place.starts_with("{fzf:") {
        f.query = true;
        return (f, place.to_string());
    }
    for c in place.chars().skip(1) {
        match c {
            '*' => f.matched = true,
            '+' => f.selected = true,
            's' => f.keep_space = true,
            'n' => f.number = true,
            'f' => f.file = true,
            'r' => f.raw = true,
            _ => {
                f.query |= c == 'q';
                name.push(c);
            }
        }
    }
    (f, name)
}

pub fn wants(template: &str) -> Wants {
    let mut wants = Wants::default();
    for (from, to, escaped) in places(template.as_bytes()) {
        if !escaped {
            let (f, _) = flags(&template[from..to]);
            wants.places = true;
            wants.selected |= f.selected;
            wants.matched |= f.matched;
            wants.query |= f.query;
        }
    }
    wants
}

fn quote(text: &[u8], out: &mut Vec<u8>) {
    out.push(b'\'');
    for &b in text {
        if b == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
}

fn ranges(list: &str) -> Option<Vec<Field>> {
    list.split(',').map(opts::field).collect()
}

/// The asked fields of a text, one after the other.
fn cut(text: &[u8], delim: &Delim, fields: &[Field]) -> String {
    let mut chars = Vec::new();
    pattern::decode_into(text, &mut chars);
    let tokens = pattern::tokenize(text, &chars, delim);
    pattern::transform(&tokens, fields).into_iter().flat_map(|r| chars[r].iter()).collect()
}

fn temporary(content: &[u8]) -> Option<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..100 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("fzf-temp-{}-{n}", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
            Ok(mut file) => return file.write_all(content).is_ok().then_some(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => break,
        }
    }
    None
}

fn replace(opts: &Opts, place: &str, source: &Source, out: &mut Vec<u8>, files: &mut Vec<PathBuf>) {
    let (f, name) = flags(place);
    match &*name {
        "{q}" | "{fzf:query}" => return quote(source.query.as_bytes(), out),
        "{fzf:action}" => return out.extend_from_slice(source.action.as_bytes()),
        "{fzf:prompt}" => return quote(source.prompt.as_bytes(), out),
        _ => {}
    }
    let inner = &name[1..name.len() - 1];
    if let Some(list) = inner.strip_prefix("q:") {
        return match ranges(list) {
            Some(fields) => {
                let text = cut(source.query.as_bytes(), &Delim::Awk, &fields);
                quote(if f.keep_space { &text } else { text.trim() }.as_bytes(), out)
            }
            None => out.extend_from_slice(name.as_bytes()),
        };
    }
    let fields = match inner {
        "" => None,
        list => match ranges(list) {
            Some(fields) => Some(fields),
            None => return out.extend_from_slice(name.as_bytes()),
        },
    };
    let items = if f.matched {
        source.matched
    } else if f.selected {
        source.selected
    } else {
        source.current
    };
    let mut values: Vec<Vec<u8>> = Vec::with_capacity(items.len());
    for item in items {
        let line = if opts.ansi && item.line.contains(&0x1b) { ansi::strip(item.line).into() } else { std::borrow::Cow::from(item.line) };
        let bare = f.file || f.raw;
        let mut value = Vec::new();
        match &fields {
            None if f.number => match item.index {
                Some(index) => value.extend_from_slice(index.to_string().as_bytes()),
                None => value.extend_from_slice(b"''"),
            },
            None if bare => value.extend_from_slice(&line),
            None => quote(&line, &mut value),
            Some(fields) => {
                let mut text = cut(&line, &opts.delim, fields);
                match &opts.delim {
                    Delim::Str(d) if text.as_bytes().ends_with(d) => text.truncate(text.len() - d.len()),
                    Delim::Regex(_) => {
                        let field: Vec<char> = text.chars().collect();
                        let cut = pattern::trailing(&opts.delim, &field);
                        let bytes: usize = field[field.len() - cut..].iter().map(|c| c.len_utf8()).sum();
                        text.truncate(text.len() - bytes);
                    }
                    _ => {}
                }
                let text = if f.keep_space { &text } else { text.trim() };
                if bare {
                    value.extend_from_slice(text.as_bytes());
                } else {
                    quote(text.as_bytes(), &mut value);
                }
            }
        }
        values.push(value);
    }
    if f.file {
        let end: &[u8] = if opts.print0 { b"\0" } else { b"\n" };
        let mut content = values.join(end);
        content.extend_from_slice(end);
        if let Some(path) = temporary(&content) {
            out.extend_from_slice(path.as_os_str().as_bytes());
            files.push(path);
        }
    } else {
        out.extend_from_slice(&values.join(&b' '));
    }
}

/// The command with its placeholders filled in, and the temporary files made for `{f}`.
pub fn expand(opts: &Opts, template: &str, source: &Source) -> (Vec<u8>, Vec<PathBuf>) {
    let (mut out, mut files, mut done) = (Vec::new(), Vec::new(), 0);
    for (from, to, escaped) in places(template.as_bytes()) {
        out.extend_from_slice(&template.as_bytes()[done..from]);
        done = to;
        if escaped {
            out.extend_from_slice(&template.as_bytes()[from + 1..to]);
        } else {
            replace(opts, &template[from..to], source, &mut out, &mut files);
        }
    }
    out.extend_from_slice(&template.as_bytes()[done..]);
    (out, files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_braces_are_places() {
        let found = |t: &str| places(t.as_bytes()).into_iter().map(|(a, b, e)| (t[a..b].to_string(), e)).collect::<Vec<_>>();
        for place in ["{}", "{+}", "{*}", "{s}", "{1}", "{-1..}", "{+sf1,3..}", "{r}", "{q}", "{q:1}", "{q:s2..}", "{fzf:query}", "{fzf:prompt}", "{n}", "{+n}", "{fn}", "{*nf}"] {
            assert_eq!(found(place), [(place.to_string(), false)], "{place}");
        }
        for not in ["{x}", "{ }", "{q:}", "{fzf:nope}", "{1", "${a}", "{+x}", "{nn}"] {
            assert!(found(not).is_empty(), "{not}");
        }
        assert_eq!(found(r"\{} \\{1}"), [(r"\{}".to_string(), true), (r"\{1}".to_string(), true)]);
    }

    #[test]
    fn what_they_stand_for() {
        let args = ["--delimiter=:".into()];
        let opts::Parsed::Run(opts) = opts::parse(None, args.into_iter()).unwrap() else { panic!() };
        let items = [Item { index: Some(3), line: b"it's: b :c" }, Item { index: Some(5), line: b"d:e" }];
        let source = Source { query: "one two", prompt: "> ", action: "up", current: &items[..1], selected: &items, matched: &items };
        let run = |t: &str| String::from_utf8(expand(&opts, t, &source).0).unwrap();
        assert_eq!(run("x {} {n} {1} {2..} {s2} {+2} {*n} {r2}"), r"x 'it'\''s: b :c' 3 'it'\''s' 'b :c' ' b ' 'b' 'e' 3 5 b");
        assert_eq!(run(r"{q} {q:2} {fzf:action} {fzf:prompt} \{} {x} {0}"), "'one two' 'two' up '> ' {} {x} {0}");
        let (command, files) = expand(&opts, "cat {+f}", &source);
        assert_eq!(std::fs::read(&files[0]).unwrap(), b"it's: b :c\nd:e\n");
        assert!(command.starts_with(b"cat /"));
        let _ = std::fs::remove_file(&files[0]);
        assert!(wants("{q}").query && !wants("{}").query && !wants(r"\{}").places && wants("{*f}").matched);
    }
}
