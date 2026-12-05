//! The command line and `FZF_DEFAULT_OPTS`. Search options are honoured; the options of the interface are accepted
//! and, until the interface is ported, ignored. Ported from `fzf/opts.c`.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use crate::algo::Scheme;

pub const VERSION: &str = "0.74.4-rs (fzf-compatible, filter mode only so far)";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Smart,
    Ignore,
    Respect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Crit {
    Score,
    Chunk,
    Length,
    Begin,
    End,
    Pathname,
}

/// A field index expression: 1-based, negative from the end, 0 for an open end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub begin: i64,
    pub end: i64,
}

pub enum Delim {
    Awk,
    Str(Vec<u8>),
}

pub struct Opts {
    pub extended: bool,
    pub fuzzy: bool,
    pub algo_v1: bool,
    pub normalize: bool,
    pub case: Case,
    pub sort: bool,
    pub tac: bool,
    pub scheme: Scheme,
    tiebreak: Option<Vec<Crit>>,
    pub criteria: Vec<Crit>,
    pub forward: bool,
    /// Some criterion needs the exact place where a fuzzy match starts.
    pub trace: bool,
    pub nth: Vec<Field>,
    pub with_nth: Vec<Field>,
    pub delim: Delim,
    pub filter: Option<Vec<u8>>,
    pub print_query: bool,
    pub read0: bool,
    pub print0: bool,
    pub ansi: bool,
}

pub enum Parsed {
    Run(Box<Opts>),
    /// `--help` or `--version`: print this and succeed.
    Say(&'static str),
}

const HELP: &str = "usage: fzf -f QUERY [options] < candidates

Only the non-interactive filter is ported so far. Search options: -x -e -i +i --smart-case --literal --scheme --algo
-n/--nth --with-nth -d/--delimiter --tac +s/--no-sort --tiebreak -f/--filter --print-query --read0 --print0 --ansi";

#[derive(Clone, Copy)]
enum Arg {
    None,
    One,
    /// Only as `--name=value` or glued to the short form.
    Maybe,
}

/// Options of the interface: known, so that a command line or `FZF_DEFAULT_OPTS` written for fzf is not refused.
const INTERFACE: &[(&str, char, Arg)] = &[
    ("accept-nth", '\0', Arg::One), ("disabled", '\0', Arg::None), ("track", '\0', Arg::None), ("id-nth", '\0', Arg::One),
    ("query", 'q', Arg::One), ("select-1", '1', Arg::None), ("exit-0", '0', Arg::None), ("expect", '\0', Arg::One),
    ("sync", '\0', Arg::None), ("tabstop", '\0', Arg::One), ("multi", 'm', Arg::Maybe), ("mouse", '\0', Arg::None),
    ("cycle", '\0', Arg::None), ("keep-right", '\0', Arg::None), ("scroll-off", '\0', Arg::One), ("hscroll", '\0', Arg::None),
    ("hscroll-off", '\0', Arg::One), ("filepath-word", '\0', Arg::None), ("layout", '\0', Arg::One), ("reverse", '\0', Arg::None),
    ("height", '\0', Arg::One), ("min-height", '\0', Arg::One), ("border", '\0', Arg::Maybe), ("border-label", '\0', Arg::One),
    ("border-label-pos", '\0', Arg::One), ("list-border", '\0', Arg::Maybe), ("input-border", '\0', Arg::Maybe),
    ("header-border", '\0', Arg::Maybe), ("footer-border", '\0', Arg::Maybe), ("margin", '\0', Arg::One),
    ("padding", '\0', Arg::One), ("info", '\0', Arg::One), ("inline-info", '\0', Arg::None), ("prompt", '\0', Arg::One),
    ("pointer", '\0', Arg::One), ("marker", '\0', Arg::One), ("ellipsis", '\0', Arg::One), ("header", '\0', Arg::One),
    ("header-lines", '\0', Arg::One), ("header-first", '\0', Arg::None), ("footer", '\0', Arg::One), ("no-input", '\0', Arg::None),
    ("color", '\0', Arg::One), ("black", '\0', Arg::None), ("highlight-line", '\0', Arg::None), ("wrap", '\0', Arg::None),
    ("gap", '\0', Arg::Maybe), ("history", '\0', Arg::One), ("history-size", '\0', Arg::One), ("preview", '\0', Arg::One),
    ("preview-window", '\0', Arg::One), ("preview-label", '\0', Arg::One), ("bind", '\0', Arg::One), ("hints", '\0', Arg::Maybe),
    ("unicode", '\0', Arg::None), ("listen", '\0', Arg::Maybe), ("with-shell", '\0', Arg::One), ("bold", '\0', Arg::None),
    ("scrollbar", '\0', Arg::Maybe), ("separator", '\0', Arg::One), ("ghost", '\0', Arg::One), ("style", '\0', Arg::One),
    ("tmux", '\0', Arg::Maybe), ("walker", '\0', Arg::One), ("walker-root", '\0', Arg::One), ("walker-skip", '\0', Arg::One),
    ("pointer-size", '\0', Arg::One), ("gutter", '\0', Arg::One), ("raw", '\0', Arg::None), ("jump-labels", '\0', Arg::One),
    ("no-preview", '\0', Arg::None), ("bash", '\0', Arg::None), ("zsh", '\0', Arg::None), ("fish", '\0', Arg::None),
];

const SEARCH: &[(&str, char, Arg)] = &[
    ("extended", 'x', Arg::None), ("exact", 'e', Arg::None), ("ignore-case", 'i', Arg::None), ("smart-case", '\0', Arg::None),
    ("literal", '\0', Arg::None), ("scheme", '\0', Arg::One), ("algo", '\0', Arg::One), ("nth", 'n', Arg::One),
    ("with-nth", '\0', Arg::One), ("delimiter", 'd', Arg::One), ("tac", '\0', Arg::None), ("sort", 's', Arg::None),
    ("tiebreak", '\0', Arg::One), ("filter", 'f', Arg::One), ("print-query", '\0', Arg::None), ("read0", '\0', Arg::None),
    ("print0", '\0', Arg::None), ("ansi", '\0', Arg::None), ("help", 'h', Arg::None), ("version", '\0', Arg::None),
];

fn field(s: &str) -> Option<Field> {
    let number = |s: &str| s.parse::<i64>().ok().filter(|&n| n != 0);
    let Some((a, b)) = s.split_once("..") else {
        let n = number(s)?;
        return Some(Field { begin: n, end: n });
    };
    let (begin, end) = match (a, b) {
        ("", "") => (0, 0),
        ("", b) => (0, number(b)?),
        (a, "") => (number(a)?, 0),
        (a, b) => (number(a)?, number(b)?),
    };
    if begin < 0 && end > 0 {
        return None;
    }
    // "1.." and "..-1" are open ends
    Some(Field { begin: if begin == 1 && end != 1 { 0 } else { begin }, end: if end == -1 { 0 } else { end } })
}

fn fields(spec: &str) -> Result<Vec<Field>, String> {
    spec.split(',').filter(|s| !s.is_empty()).map(|s| field(s).ok_or_else(|| format!("invalid field index expression: {spec}"))).collect()
}

fn delimiter(value: &[u8]) -> Result<Delim, String> {
    let mut d = Vec::new();
    let mut i = 0;
    while i < value.len() {
        if value[i..].starts_with(b"\\t") {
            d.push(b'\t');
            i += 2;
        } else {
            d.push(value[i]);
            i += 1;
        }
    }
    let single = String::from_utf8_lossy(&d).chars().count() == 1;
    if !single && d.iter().any(|b| b"\\.+*?()|[]{}^$".contains(b)) {
        return Err("regular expression delimiters are not ported yet".into());
    }
    Ok(Delim::Str(d))
}

fn tiebreak(value: &str) -> Result<Vec<Crit>, String> {
    let mut out = vec![Crit::Score];
    for name in value.split(',').filter(|s| !s.is_empty()) {
        let crit = match name {
            "index" => continue,
            "length" => Crit::Length,
            "begin" => Crit::Begin,
            "end" => Crit::End,
            "chunk" => Crit::Chunk,
            "pathname" => Crit::Pathname,
            _ => return Err(format!("invalid sort criterion: {name}")),
        };
        if out.len() >= 4 {
            return Err(format!("at most 3 tiebreaks are allowed: {value}"));
        }
        out.push(crit);
    }
    Ok(out)
}

impl Opts {
    fn new() -> Opts {
        Opts {
            extended: true,
            fuzzy: true,
            algo_v1: false,
            normalize: true,
            case: Case::Smart,
            sort: true,
            tac: false,
            scheme: Scheme::Default,
            tiebreak: None,
            criteria: Vec::new(),
            forward: true,
            trace: false,
            nth: Vec::new(),
            with_nth: Vec::new(),
            delim: Delim::Awk,
            filter: None,
            print_query: false,
            read0: false,
            print0: false,
            ansi: false,
        }
    }

    fn set(&mut self, name: &str, value: &[u8], negated: bool) -> Result<(), String> {
        let text = String::from_utf8_lossy(value);
        match name {
            "extended" => self.extended = !negated,
            "exact" => self.fuzzy = negated,
            "ignore-case" => self.case = if negated { Case::Respect } else { Case::Ignore },
            "smart-case" => self.case = Case::Smart,
            "literal" => self.normalize = negated,
            "scheme" => {
                self.scheme = match &*text {
                    "default" => Scheme::Default,
                    "path" => Scheme::Path,
                    "history" => Scheme::History,
                    _ => return Err(format!("invalid scoring scheme: {text} (expected: default|path|history)")),
                }
            }
            "algo" => {
                self.algo_v1 = match &*text {
                    "v1" => true,
                    "v2" => false,
                    _ => return Err(format!("invalid algorithm (expected: v1 or v2): {text}")),
                }
            }
            "nth" => self.nth = fields(&text)?,
            "with-nth" if text.contains('{') => return Err("--with-nth templates are not ported yet".into()),
            "with-nth" => self.with_nth = fields(&text)?,
            "delimiter" => self.delim = delimiter(value)?,
            "tac" => self.tac = !negated,
            "sort" => self.sort = !negated,
            "tiebreak" => self.tiebreak = Some(tiebreak(&text)?),
            "filter" => self.filter = Some(value.to_vec()),
            "print-query" => self.print_query = !negated,
            "read0" => self.read0 = !negated,
            "print0" => self.print0 = !negated,
            "ansi" => self.ansi = !negated,
            _ => {}
        }
        Ok(())
    }

    /// Values that follow from several options.
    fn finish(&mut self) {
        self.criteria = self.tiebreak.take().unwrap_or_else(|| match self.scheme {
            Scheme::Default => vec![Crit::Score, Crit::Length],
            Scheme::Path => vec![Crit::Score, Crit::Pathname, Crit::Length],
            Scheme::History => vec![Crit::Score],
        });
        self.forward = true;
        for crit in self.criteria[1..].iter().rev() {
            match crit {
                Crit::End | Crit::Pathname => self.forward = false,
                Crit::Begin => self.forward = true,
                _ => {}
            }
        }
        self.trace = self.criteria[1..].iter().any(|c| matches!(c, Crit::Chunk | Crit::Pathname));
    }
}

fn lookup(long: Option<&str>, short: char) -> Option<(&'static str, Arg)> {
    SEARCH
        .iter()
        .chain(INTERFACE)
        .find(|o| match long {
            Some(name) => o.0 == name,
            None => o.1 == short,
        })
        .map(|o| (o.0, o.2))
}

/// Applies a list of arguments. Returns what to print when it was `--help` or `--version`.
fn apply(opts: &mut Opts, args: &[Vec<u8>]) -> Result<Option<&'static str>, String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i][..];
        i += 1;
        let shown = String::from_utf8_lossy(arg);
        let unknown = || format!("unknown option: {shown}");
        let (name, kind, negated, glued) = if let Some(long) = arg.strip_prefix(b"--") {
            let (key, value) = match long.iter().position(|&b| b == b'=') {
                Some(at) => (&long[..at], Some(&long[at + 1..])),
                None => (long, None),
            };
            let key = std::str::from_utf8(key).map_err(|_| unknown())?;
            let (found, negated) = match lookup(Some(key), '\0') {
                Some(o) => (o, false),
                None => (key.strip_prefix("no-").and_then(|k| lookup(Some(k), '\0')).ok_or_else(unknown)?, true),
            };
            if value.is_some() && matches!(found.1, Arg::None) {
                return Err(format!("option does not take a value: {shown}"));
            }
            (found.0, found.1, negated, value)
        } else if arg.len() >= 2 && (arg[0] == b'-' || arg[0] == b'+') {
            let found = lookup(None, arg[1] as char).ok_or_else(unknown)?;
            let rest = (arg.len() > 2).then(|| &arg[2..]);
            if rest.is_some() && matches!(found.1, Arg::None) {
                return Err(unknown());
            }
            (found.0, found.1, arg[0] == b'+', rest)
        } else {
            return Err(unknown());
        };
        let value: &[u8] = match (kind, glued) {
            (_, Some(v)) => v,
            // "--no-color" and its like take nothing
            (Arg::One, None) if !negated => {
                let next = args.get(i).ok_or_else(|| format!("option requires an argument: {shown}"))?;
                i += 1;
                next
            }
            _ => b"",
        };
        match name {
            "help" => return Ok(Some(HELP)),
            "version" => return Ok(Some(VERSION)),
            _ => opts.set(name, value, negated)?,
        }
    }
    Ok(None)
}

/// Splits `FZF_DEFAULT_OPTS` like a shell does, with quotes and backslashes and nothing more.
fn words(s: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut word, mut inside, mut quote) = (Vec::new(), false, None);
    let mut it = s.iter().copied().peekable();
    while let Some(c) = it.next() {
        if quote.is_none() && matches!(c, b' ' | b'\t' | b'\n') {
            if inside {
                out.push(std::mem::take(&mut word));
                inside = false;
            }
            continue;
        }
        inside = true;
        match quote {
            Some(q) if c == q => quote = None,
            Some(b'"') if c == b'\\' && it.peek().is_some() => word.extend(it.next()),
            Some(_) => word.push(c),
            None if c == b'\'' || c == b'"' => quote = Some(c),
            None if c == b'\\' && it.peek().is_some() => word.extend(it.next()),
            None => word.push(c),
        }
    }
    if inside {
        out.push(word);
    }
    out
}

pub fn parse(defaults: Option<OsString>, args: impl Iterator<Item = OsString>) -> Result<Parsed, String> {
    let mut opts = Opts::new();
    let defaults = defaults.map(OsString::into_vec).unwrap_or_default();
    let args: Vec<Vec<u8>> = args.map(OsString::into_vec).collect();
    for list in [words(&defaults), args] {
        if let Some(text) = apply(&mut opts, &list)? {
            return Ok(Parsed::Say(text));
        }
    }
    opts.finish();
    Ok(Parsed::Run(Box::new(opts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_expressions() {
        let f = |begin, end| Some(Field { begin, end });
        assert_eq!(field("2"), f(2, 2));
        assert_eq!(field("-1"), f(-1, -1));
        assert_eq!(field(".."), f(0, 0));
        assert_eq!(field("1.."), f(0, 0));
        assert_eq!(field("2..-1"), f(2, 0));
        assert_eq!(field("..3"), f(0, 3));
        assert_eq!(field("-3..-2"), f(-3, -2));
        assert_eq!(field("0"), None);
        assert_eq!(field("-2..3"), None);
        assert_eq!(field("a"), None);
    }

    #[test]
    fn default_options_are_split_like_a_shell_does() {
        let got = words(br#"--prompt='a b' -e  "x\"y" z\ w ''"#);
        let want: &[&[u8]] = &[b"--prompt=a b", b"-e", b"x\"y", b"z w", b""];
        assert_eq!(got, want);
    }
}
