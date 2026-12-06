//! The command line and `FZF_DEFAULT_OPTS`. Options of parts of fzf that are not ported are accepted: the filter
//! ignores them, the interface names the first one and refuses to start. Ported from `fzf/opts.c`.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use crate::algo::Scheme;
use crate::bind::{self, Keymap, Kind, Trigger};
use crate::keys::Key;
use crate::frame::{LabelPos, Size, parse_label_pos, parse_sides};
use crate::theme::Theme;
use crate::width::width;
use crate::window::{self, PreviewWindow, Shape};

pub const VERSION: &str = "0.74.4-rs (fzf-compatible)";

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

#[derive(Clone)]
pub enum Delim {
    Awk,
    Str(Vec<u8>),
    Regex(crate::regex::Regex),
}

/// A piece of what `--accept-nth` prints.
#[derive(Clone)]
pub enum Part {
    Text(Vec<u8>),
    Fields(Vec<Field>),
    /// The number of the line, from 0.
    Index,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Default,
    Reverse,
    ReverseList,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Info {
    Default,
    Inline,
    InlineRight,
    Right,
    Hidden,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Height {
    pub value: usize,
    pub percent: bool,
    /// `~`: no more rows than there are lines to show.
    pub fit: bool,
    /// `-N`: all rows of the terminal but N.
    pub short_of: bool,
}

/// What the built-in walker lists, from `--walker`, `--walker-root` and `--walker-skip`.
#[derive(Clone)]
pub struct Walker {
    pub file: bool,
    pub dir: bool,
    pub follow: bool,
    pub hidden: bool,
    /// Where it starts; none means the current directory.
    pub roots: Vec<Vec<u8>>,
    /// The names of directories it does not enter.
    pub skip: Vec<Vec<u8>>,
}

impl Default for Walker {
    fn default() -> Walker {
        Walker { file: true, dir: false, follow: true, hidden: true, roots: Vec::new(), skip: vec![b".git".to_vec(), b"node_modules".to_vec()] }
    }
}

#[derive(Clone)]
pub struct Opts {
    pub query: Vec<u8>,
    /// Ours: when nothing matches, look for the words with mistakes in them.
    pub typos: bool,
    pub select_1: bool,
    pub exit_0: bool,
    pub sync: bool,
    pub expect: Vec<(Key, String)>,
    /// What `--bind` and `--toggle-sort` gave.
    binds: Keymap,
    /// That over the bindings there are from the start.
    pub keymap: Keymap,
    /// `reload` or `reload-sync` bound to `start`, which makes the first input; whether it was the latter.
    pub start_reload: Option<(String, bool)>,
    /// Some key toggles sorting, and the counts say how it is.
    pub toggle_sort: bool,
    /// `--disabled`: the query does not search.
    pub disabled: bool,
    pub tabstop: usize,
    /// How many lines can be chosen; 0 without `--multi`.
    pub multi: usize,
    pub mouse: bool,
    pub cycle: bool,
    pub keep_right: bool,
    pub hscroll: bool,
    pub hscroll_off: usize,
    pub scroll_off: usize,
    pub layout: Layout,
    pub height: Option<Height>,
    /// Rows, and whether they are rows of the list (`10+`).
    pub min_height: (usize, bool),
    pub info: Info,
    pub info_prefix: Option<String>,
    pub prompt: String,
    pub pointer: Option<String>,
    pub marker: Option<String>,
    pub gutter: Option<String>,
    pub gutter_raw: Option<String>,
    pub ellipsis: Option<String>,
    pub scrollbar: Option<String>,
    /// The command of `--preview`.
    pub preview: Option<String>,
    pub preview_window: PreviewWindow,
    /// `preview(...)` opened the window although there is no command of its own.
    pub preview_forced: bool,
    /// `hide-header`.
    pub header_hidden: bool,
    /// `--with-shell`: the program that runs commands, with its arguments.
    pub with_shell: Option<String>,
    pub separator: Option<String>,
    pub header: Option<Vec<u8>>,
    pub header_lines: usize,
    pub header_first: bool,
    pub footer: Option<Vec<u8>>,
    /// The borders of the sections. The footer's is a line until told otherwise.
    pub list_border: Shape,
    pub input_border: Shape,
    pub header_border: Shape,
    /// `--header-lines-border`: the lines of `--header-lines` in a section of their own.
    pub header_lines_border: Option<Shape>,
    pub footer_border: Shape,
    /// The labels on those borders, with their places.
    pub labels: [(String, LabelPos); 4],
    /// What `--X-border` alone gives: rounded, or what `--style=full:SHAPE` set.
    pub default_border: Shape,
    /// `--margin` and `--padding`: top, right, bottom, left.
    pub margin: [Size; 4],
    pub padding: [Size; 4],
    /// `--border`, with its label.
    pub border: Shape,
    pub border_label: String,
    pub border_label_pos: LabelPos,
    /// The label of the preview window and its place.
    pub preview_label: (String, LabelPos),
    pub walker: Walker,
    pub no_input: bool,
    pub colors: Vec<String>,
    pub no_color: bool,
    pub highlight_line: bool,
    /// `--wrap`: long items go on over several lines.
    pub wrap: Wrap,
    /// `--wrap-sign` and `--preview-wrap-sign`: what starts the lines after the first.
    pub wrap_sign: Option<String>,
    pub preview_wrap_sign: Option<String>,
    /// `--no-multi-line` turns it off: an item of several lines is shown as one.
    pub multi_line: bool,
    pub raw: bool,
    pub marker_multi_line: Option<String>,
    pub unicode: bool,
    pub bold: bool,
    pub ghost: String,
    pub accept_nth: Vec<Part>,
    /// Options given that ask for something not ported yet.
    pub unported: Vec<&'static str>,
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
    /// `--with-nth` written as a template with fields in braces.
    pub with_template: Option<Vec<Part>>,
    /// The file of `--history` and the most entries it keeps.
    pub history: Option<String>,
    /// `--gap`: the empty rows after each item, and `--gap-line`: what the last of them is drawn with (None is the
    /// default, an empty text no line).
    pub gap: usize,
    pub gap_line: Option<String>,
    pub history_size: usize,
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

const HELP: &str = "usage: fzf [options] < candidates

Search:    -x -e -i +i --smart-case --literal --scheme --algo -n/--nth --with-nth -d/--delimiter --tac +s/--no-sort
           --tiebreak
Interface: -q/--query -1/--select-1 -0/--exit-0 --sync -m/--multi[=N] --cycle --no-mouse --expect --layout --reverse
           --height --min-height --info --inline-info --prompt --pointer --marker --marker-multi-line --gutter --gutter-raw --ellipsis --ghost
           --separator --scrollbar --header --header-lines --header-first --footer --list-border --input-border --header-border --footer-border[=SHAPE] --list-label --input-label --header-label --footer-label --preview-label (-pos) --style=default|minimal|full[:SHAPE] --no-input
           --color --no-color --highlight-line --no-bold --no-unicode --tabstop --keep-right --no-hscroll --hscroll-off
           --scroll-off --disabled
Keys:      --bind --toggle-sort
Preview:   --preview --preview-window --preview-border --no-preview --with-shell
Other:     -f/--filter --print-query --accept-nth --read0 --print0 --ansi
Not in fzf: --typos: a word of 5 characters or more written without ' ^ $ ! is also found with a mistake in it
           (a character wrong, missing, added, or two swapped), of 9 or more with two

Not ported yet: {n} in --with-nth --header-lines-border=line|inline --track --listen";

#[derive(Clone, Copy)]
enum Arg {
    None,
    One,
    /// Only as `--name=value` or glued to the short form.
    Maybe,
}

/// How long items are shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wrap {
    Off,
    Char,
    Word,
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
    ("header-border", '\0', Arg::Maybe), ("footer-border", '\0', Arg::Maybe), ("header-lines-border", '\0', Arg::Maybe),
    ("list-label", '\0', Arg::One), ("list-label-pos", '\0', Arg::One), ("input-label", '\0', Arg::One),
    ("input-label-pos", '\0', Arg::One), ("header-label", '\0', Arg::One), ("header-label-pos", '\0', Arg::One),
    ("footer-label", '\0', Arg::One), ("footer-label-pos", '\0', Arg::One), ("margin", '\0', Arg::One),
    ("padding", '\0', Arg::One), ("info", '\0', Arg::One), ("inline-info", '\0', Arg::None), ("prompt", '\0', Arg::One),
    ("pointer", '\0', Arg::One), ("marker", '\0', Arg::One), ("marker-multi-line", '\0', Arg::One), ("ellipsis", '\0', Arg::One), ("header", '\0', Arg::One),
    ("header-lines", '\0', Arg::One), ("header-first", '\0', Arg::None), ("footer", '\0', Arg::One), ("no-input", '\0', Arg::None),
    ("color", '\0', Arg::One), ("black", '\0', Arg::None), ("highlight-line", '\0', Arg::None), ("wrap", '\0', Arg::Maybe), ("wrap-word", '\0', Arg::None),
    ("wrap-sign", '\0', Arg::One), ("preview-wrap-sign", '\0', Arg::One), ("multi-line", '\0', Arg::None),
    ("gap", '\0', Arg::Maybe), ("gap-line", '\0', Arg::Maybe), ("history", '\0', Arg::One), ("history-size", '\0', Arg::One), ("preview", '\0', Arg::One),
    ("preview-window", '\0', Arg::One), ("preview-label", '\0', Arg::One), ("preview-label-pos", '\0', Arg::One), ("preview-border", '\0', Arg::Maybe), ("bind", '\0', Arg::One), ("hints", '\0', Arg::Maybe),
    ("unicode", '\0', Arg::None), ("listen", '\0', Arg::Maybe), ("with-shell", '\0', Arg::One), ("bold", '\0', Arg::None),
    ("scrollbar", '\0', Arg::Maybe), ("separator", '\0', Arg::One), ("ghost", '\0', Arg::One), ("style", '\0', Arg::One),
    ("tmux", '\0', Arg::Maybe), ("walker", '\0', Arg::One), ("walker-root", '\0', Arg::One), ("walker-skip", '\0', Arg::One),
    ("pointer-size", '\0', Arg::One), ("gutter", '\0', Arg::One), ("gutter-raw", '\0', Arg::One), ("raw", '\0', Arg::None), ("jump-labels", '\0', Arg::One),
    ("no-preview", '\0', Arg::None), ("bash", '\0', Arg::None), ("zsh", '\0', Arg::None), ("fish", '\0', Arg::None),
    ("input", '\0', Arg::None), ("enabled", '\0', Arg::None), ("phony", '\0', Arg::None), ("toggle-sort", '\0', Arg::One),
];

const SEARCH: &[(&str, char, Arg)] = &[
    ("extended", 'x', Arg::None), ("exact", 'e', Arg::None), ("ignore-case", 'i', Arg::None), ("smart-case", '\0', Arg::None),
    ("literal", '\0', Arg::None), ("scheme", '\0', Arg::One), ("algo", '\0', Arg::One), ("nth", 'n', Arg::One),
    ("with-nth", '\0', Arg::One), ("delimiter", 'd', Arg::One), ("tac", '\0', Arg::None), ("sort", 's', Arg::None),
    ("tiebreak", '\0', Arg::One), ("filter", 'f', Arg::One), ("print-query", '\0', Arg::None), ("read0", '\0', Arg::None),
    ("print0", '\0', Arg::None), ("ansi", '\0', Arg::None), ("help", 'h', Arg::None), ("version", '\0', Arg::None),
    ("typos", '\0', Arg::None),
];

pub fn field(s: &str) -> Option<Field> {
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
    // a pattern with a special character that is valid as a regular expression is one; any other is plain text
    if !single
        && d.iter().any(|b| b"\\.+*?()|[]{}^$".contains(b))
        && let Some(regex) = std::str::from_utf8(&d).ok().and_then(crate::regex::Regex::new)
    {
        return Ok(Delim::Regex(regex));
    }
    Ok(Delim::Str(d))
}

fn number(name: &str, value: &str) -> Result<usize, String> {
    value.parse().map_err(|_| format!("invalid value for --{name}: {value}"))
}

fn height(value: &str) -> Result<Height, String> {
    let invalid = || format!("invalid height: {value}");
    let (rest, fit) = value.strip_prefix('~').map_or((value, false), |r| (r, true));
    let (rest, short_of) = rest.strip_prefix('-').map_or((rest, false), |r| (r, true));
    let (rest, percent) = rest.strip_suffix('%').map_or((rest, false), |r| (r, true));
    let value: usize = rest.parse().map_err(|_| invalid())?;
    if (percent && value > 100) || (fit && short_of) {
        return Err(invalid());
    }
    Ok(Height { value, percent, fit, short_of })
}

/// `--accept-nth`: field expressions, or a text with `{...}` places for field expressions and `{n}`.
fn template(spec: &str) -> Result<Vec<Part>, String> {
    if !spec.contains('{') {
        return fields(spec).map(|f| vec![Part::Fields(f)]).map_err(|_| format!("template should include at least 1 placeholder: {spec}"));
    }
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut rest = spec;
    while let Some(open) = rest.find('{') {
        let place = rest[open + 1..].find('}').map(|close| &rest[open + 1..open + 1 + close]);
        let part = place.and_then(|p| match p {
            "n" => Some(Part::Index),
            "" => None,
            _ => fields(p).ok().map(Part::Fields),
        });
        text.push_str(&rest[..open]);
        match (part, place) {
            (Some(part), Some(place)) => {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text).into_bytes()));
                }
                parts.push(part);
                rest = &rest[open + place.len() + 2..];
            }
            _ => {
                text.push('{');
                rest = &rest[open + 1..];
            }
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        parts.push(Part::Text(text.into_bytes()));
    }
    if !parts.iter().any(|p| !matches!(p, Part::Text(_))) {
        return Err(format!("template should include at least 1 placeholder: {spec}"));
    }
    Ok(parts)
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
    /// Whether the lines are shown and searched as something other than they are, by `--with-nth`.
    pub fn transforms(&self) -> bool {
        !self.with_nth.is_empty() || self.with_template.is_some()
    }

    fn new() -> Opts {
        Opts {
            query: Vec::new(),
            typos: false,
            select_1: false,
            exit_0: false,
            sync: false,
            expect: Vec::new(),
            binds: Keymap::new(),
            keymap: Keymap::new(),
            start_reload: None,
            toggle_sort: false,
            wrap: Wrap::Off,
            wrap_sign: None,
            preview_wrap_sign: None,
            multi_line: true,
            raw: false,
            marker_multi_line: None,
            disabled: false,
            tabstop: 8,
            multi: 0,
            mouse: true,
            cycle: false,
            keep_right: false,
            hscroll: true,
            hscroll_off: 10,
            scroll_off: 3,
            layout: Layout::Default,
            height: None,
            min_height: (10, true),
            info: Info::Default,
            info_prefix: None,
            prompt: "> ".into(),
            pointer: None,
            marker: None,
            gutter: None,
            gutter_raw: None,
            ellipsis: None,
            scrollbar: None,
            preview: None,
            preview_window: PreviewWindow::default(),
            preview_forced: false,
            header_hidden: false,
            with_shell: None,
            separator: None,
            header: None,
            header_lines: 0,
            header_first: false,
            footer: None,
            list_border: Shape::None,
            input_border: Shape::None,
            header_border: Shape::None,
            header_lines_border: None,
            footer_border: Shape::Line,
            labels: Default::default(),
            default_border: Shape::Rounded,
            margin: [Size::default(); 4],
            padding: [Size::default(); 4],
            border: Shape::None,
            border_label: String::new(),
            border_label_pos: LabelPos::default(),
            preview_label: Default::default(),
            walker: Walker::default(),
            no_input: false,
            colors: Vec::new(),
            no_color: false,
            highlight_line: false,
            unicode: true,
            bold: true,
            ghost: String::new(),
            accept_nth: Vec::new(),
            unported: Vec::new(),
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
            with_template: None,
            history: None,
            gap: 0,
            gap_line: None,
            history_size: 1000,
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
            "with-nth" if text.contains('{') => {
                let parts = template(&text)?;
                if parts.iter().any(|p| matches!(p, Part::Index)) {
                    return Err("{n} in --with-nth is not ported yet".into());
                }
                self.with_nth.clear();
                self.with_template = Some(parts);
            }
            "with-nth" => {
                self.with_template = None;
                self.with_nth = fields(&text).map_err(|_| format!("template should include at least 1 placeholder: {text}"))?;
            }
            "delimiter" => self.delim = delimiter(value)?,
            "tac" => self.tac = !negated,
            "sort" => self.sort = !negated,
            "tiebreak" => self.tiebreak = Some(tiebreak(&text)?),
            "filter" => self.filter = Some(value.to_vec()),
            "print-query" => self.print_query = !negated,
            "read0" => self.read0 = !negated,
            "print0" => self.print0 = !negated,
            "ansi" => self.ansi = !negated,
            "accept-nth" => self.accept_nth = if negated { Vec::new() } else { template(&text)? },
            "header-lines" => self.header_lines = if negated { 0 } else { number(name, &text)? },
            "query" => self.query = value.to_vec(),
            "typos" => self.typos = !negated,
            "select-1" => self.select_1 = !negated,
            "exit-0" => self.exit_0 = !negated,
            "sync" => self.sync = !negated,
            "expect" if negated => self.expect.clear(),
            "expect" => {
                for (trigger, written) in bind::chords(&text, "key names required")? {
                    if let Trigger::Key(key) = trigger {
                        self.expect.retain(|e| e.0 != key);
                        self.expect.push((key, written));
                    }
                }
            }
            "bind" if !negated => bind::parse(&mut self.binds, &text)?,
            "toggle-sort" if !negated => match bind::chords(&text, "key name required")?.as_slice() {
                [(trigger, _)] => {
                    self.binds.insert(*trigger, vec![bind::Action::new(Kind::ToggleSort)]);
                }
                _ => return Err("multiple keys specified".into()),
            },
            "disabled" | "phony" => self.disabled = !negated,
            "enabled" => self.disabled = negated,
            "tabstop" => self.tabstop = number(name, &text)?.clamp(1, 1000),
            "multi" => {
                self.multi = match &*text {
                    _ if negated => 0,
                    "" => usize::MAX,
                    n => number(name, n)?,
                }
            }
            "mouse" => self.mouse = !negated,
            "cycle" => self.cycle = !negated,
            "keep-right" => self.keep_right = !negated,
            "hscroll" => self.hscroll = !negated,
            "hscroll-off" => self.hscroll_off = number(name, &text)?,
            "scroll-off" => self.scroll_off = number(name, &text)?,
            "layout" => {
                self.layout = match &*text {
                    "default" => Layout::Default,
                    "reverse" => Layout::Reverse,
                    "reverse-list" => Layout::ReverseList,
                    _ => return Err(format!("invalid layout: {text} (expected: default / reverse / reverse-list)")),
                }
            }
            "reverse" => self.layout = if negated { Layout::Default } else { Layout::Reverse },
            "height" => self.height = if negated { None } else { Some(height(&text)?) },
            "min-height" => {
                let (rows, of_list) = text.strip_suffix('+').map_or((&*text, false), |t| (t, true));
                self.min_height = (number(name, rows)?, of_list);
            }
            "info" if negated => self.info = Info::Hidden,
            "info" => {
                let (style, prefix) = text.split_once(':').map_or((&*text, None), |(s, p)| (s, Some(p)));
                self.info = match style {
                    "default" => Info::Default,
                    "inline" => Info::Inline,
                    "inline-right" => Info::InlineRight,
                    "right" => Info::Right,
                    "hidden" => Info::Hidden,
                    _ => return Err(format!("invalid info style: {text} (expected: default|right|hidden|inline[-right][:PREFIX])")),
                };
                self.info_prefix = prefix.map(str::to_string);
            }
            "inline-info" => self.info = if negated { Info::Default } else { Info::Inline },
            "prompt" => self.prompt = text.into_owned(),
            "pointer" => self.pointer = Some(text.into_owned()),
            "marker" => self.marker = Some(text.into_owned()),
            "marker-multi-line" => self.marker_multi_line = Some(text.into_owned()),
            "gutter" => self.gutter = Some(text.into_owned()),
            "gutter-raw" => self.gutter_raw = Some(text.into_owned()),
            "ellipsis" => self.ellipsis = Some(text.into_owned()),
            "ghost" => self.ghost = if negated { String::new() } else { text.into_owned() },
            "scrollbar" if negated => self.scrollbar = Some(String::new()),
            "scrollbar" if text.chars().count() > 2 => return Err("--scrollbar should be given one or two characters".into()),
            "scrollbar" if text.chars().any(|c| width(c) != 1) => return Err("scrollbar display width should be 1".into()),
            "scrollbar" => self.scrollbar = (!value.is_empty()).then(|| text.into_owned()),
            "separator" if negated => self.separator = Some(String::new()),
            "separator" => self.separator = Some(text.into_owned()),
            "header" => self.header = (!negated).then(|| value.to_vec()),
            "header-first" => self.header_first = !negated,
            "footer" => self.footer = (!negated).then(|| value.to_vec()),
            "no-input" => self.no_input = !negated,
            "input" => self.no_input = negated,
            "color" if negated => self.no_color = true,
            "color" => {
                Theme::dark().apply(&text)?;
                // naming colours again after --no-color brings them back
                self.no_color = false;
                self.colors.push(text.into_owned());
            }
            "highlight-line" => self.highlight_line = !negated,
            "unicode" => self.unicode = !negated,
            "bold" => self.bold = !negated,
            "list-border" | "input-border" | "header-border" | "footer-border" => {
                let shape = if negated { Shape::None } else { self.section_border(name, &text, value.is_empty())? };
                match name {
                    "list-border" => self.list_border = shape,
                    "input-border" => self.input_border = shape,
                    "header-border" => self.header_border = shape,
                    _ => self.footer_border = shape,
                }
            }
            "header-lines-border" => {
                self.header_lines_border = if negated {
                    None
                } else {
                    match self.section_border(name, &text, value.is_empty())? {
                        Shape::Line => return Err("--header-lines-border=line is not ported yet".into()),
                        shape => Some(shape),
                    }
                }
            }
            "list-label" | "input-label" | "header-label" | "footer-label" => {
                let n = ["list-label", "input-label", "header-label", "footer-label"].iter().position(|&l| l == name).unwrap_or(0);
                self.labels[n].0 = if negated { String::new() } else { text.clone().into_owned() };
            }
            "list-label-pos" | "input-label-pos" | "header-label-pos" | "footer-label-pos" => {
                let n = ["list-label-pos", "input-label-pos", "header-label-pos", "footer-label-pos"].iter().position(|&l| l == name).unwrap_or(0);
                self.labels[n].1 = parse_label_pos(&text)?;
            }
            "border" => self.border = if negated { Shape::None } else { border_shape(&text)? },
            "border-label" => self.border_label = if negated { String::new() } else { text.clone().into_owned() },
            "border-label-pos" => self.border_label_pos = parse_label_pos(&text)?,
            "margin" => self.margin = parse_sides("margin", &text)?,
            "padding" => self.padding = parse_sides("padding", &text)?,
            "style" => self.style(&text)?,
            "preview" => self.preview = (!negated && !value.is_empty()).then(|| text.into_owned()),
            "no-preview" => self.preview = None,
            "preview-window" if !negated => self.preview_window.parse(&text)?,
            "preview-border" if negated => self.preview_window.set_shape(Shape::None),
            "preview-border" => {
                let shape = window::shape(&text).ok_or_else(|| format!("invalid border style: {text}"))?;
                self.preview_window.set_shape(shape);
            }
            "preview-label" => self.preview_label.0 = if negated { String::new() } else { text.clone().into_owned() },
            "preview-label-pos" => self.preview_label.1 = parse_label_pos(&text)?,
            "with-shell" => self.with_shell = (!negated && !value.is_empty()).then(|| text.into_owned()),
            "track" => self.refuse("track", !negated),
            "id-nth" => self.refuse("id-nth", !negated),
            "wrap" => {
                self.wrap = match (negated, &*text) {
                    (true, _) => Wrap::Off,
                    (false, "" | "char") => Wrap::Char,
                    (false, "word") => Wrap::Word,
                    (false, other) => return Err(format!("invalid wrap mode: {other} (expected: char / word)")),
                }
            }
            "wrap-word" => self.wrap = if negated { Wrap::Off } else { Wrap::Word },
            "wrap-sign" => self.wrap_sign = Some(text.clone().into_owned()),
            "preview-wrap-sign" => self.preview_wrap_sign = Some(text.clone().into_owned()),
            "multi-line" => self.multi_line = !negated,
            "walker" if !negated => {
                let mut walker = Walker { file: false, follow: false, hidden: false, ..Walker::default() };
                for word in text.split(',').filter(|w| !w.is_empty()) {
                    match word {
                        "file" => walker.file = true,
                        "dir" => walker.dir = true,
                        "follow" => walker.follow = true,
                        "hidden" => walker.hidden = true,
                        _ => return Err(format!("invalid walker option: {word}")),
                    }
                }
                if !walker.file && !walker.dir {
                    return Err("at least one of 'file' or 'dir' should be specified".into());
                }
                walker.roots = std::mem::take(&mut self.walker.roots);
                walker.skip = std::mem::take(&mut self.walker.skip);
                self.walker = walker;
            }
            "walker-root" if !negated => self.walker.roots = vec![value.to_vec()],
            "walker-skip" if !negated => self.walker.skip = value.split(|&b| b == b',').filter(|n| !n.is_empty()).map(<[u8]>::to_vec).collect(),
            "gap" => {
                self.gap = match &*text {
                    _ if negated => 0,
                    "" => 1,
                    n => n.parse::<i64>().map_err(|_| format!("not a valid integer: {n}"))?.max(0) as usize,
                }
            }
            // a bare `--gap-line` is the default line, `--gap-line=` none
            "gap-line" if negated => self.gap_line = Some(String::new()),
            "gap-line" => self.gap_line = (&*text != "\0").then(|| text.clone().into_owned()),
            "history" => self.history = (!negated).then(|| text.clone().into_owned()),
            "history-size" if !negated => {
                self.history_size = text.parse().ok().filter(|&n| n >= 1).ok_or("history max must be a positive integer")?;
            }
            "hints" => self.refuse("hints", !negated),
            "listen" => self.refuse("listen", !negated),
            "raw" => self.raw = !negated,
            "filepath-word" => self.refuse("filepath-word", !negated),
            "black" => self.refuse("black", !negated),
            // what is left changes nothing without the parts above, or nothing here at all
            _ => {}
        }
        Ok(())
    }

    /// The character of the thumb of the list's scrollbar; nothing without a scrollbar.
    pub fn list_scrollbar(&self) -> String {
        self.thumb(0)
    }

    /// That of the preview's, which `--scrollbar` may give as a second character.
    pub fn preview_scrollbar(&self) -> String {
        self.thumb(1)
    }

    fn thumb(&self, n: usize) -> String {
        match &self.scrollbar {
            None => if self.unicode { "│" } else { "|" }.into(),
            Some(given) => given.chars().nth(n).or_else(|| given.chars().next()).map(String::from).unwrap_or_default(),
        }
    }

    /// The shape given to a section's border; no shape is the default one, and a list has no `line`.
    fn section_border(&self, name: &str, text: &str, bare: bool) -> Result<Shape, String> {
        if bare {
            return Ok(if name == "list-border" && self.default_border == Shape::Line { Shape::Rounded } else { self.default_border });
        }
        match border_shape(text)? {
            Shape::Line if name == "list-border" => Err("line style is not supported for list border".into()),
            Shape::Inline => Err(format!("--{name}=inline is not ported yet")),
            shape => Ok(shape),
        }
    }

    /// `--style=default|minimal|full[:SHAPE]`: sets what it sets at once, so that options after it win.
    fn style(&mut self, text: &str) -> Result<(), String> {
        self.default_border = Shape::Rounded;
        match text.to_lowercase().as_str() {
            "default" | "minimal" => {
                let minimal = text.eq_ignore_ascii_case("minimal");
                (self.list_border, self.input_border, self.header_border) = (Shape::None, Shape::None, Shape::None);
                self.footer_border = Shape::Line;
                self.preview_window.set_shape(if minimal { Shape::Line } else { Shape::Rounded });
                self.preview_window.info = !minimal;
                self.info = Info::Default;
                self.separator = minimal.then(String::new);
                self.scrollbar = minimal.then(String::new);
                self.highlight_line = false;
                if minimal {
                    self.gutter = Some(" ".into());
                    self.colors.push("gutter:-1".into());
                }
            }
            other => {
                let (name, shape) = other.split_once(':').map_or((other, ""), |(n, s)| (n, s));
                if name != "full" {
                    return Err(format!("unsupported style preset: {text}"));
                }
                if !shape.is_empty() {
                    self.default_border = border_shape(shape)?;
                }
                let shape = self.default_border;
                if shape != Shape::Line {
                    self.list_border = shape;
                }
                (self.input_border, self.header_border, self.footer_border) = (shape, shape, shape);
                self.preview_window.set_shape(shape);
                self.preview_window.info = true;
                if shape == Shape::Line {
                    self.border = shape;
                }
                self.info = Info::InlineRight;
                self.separator = None;
                self.scrollbar = None;
                self.highlight_line = true;
            }
        }
        Ok(())
    }

    fn refuse(&mut self, name: &'static str, asked: bool) {
        self.unported.retain(|&n| n != name);
        if asked {
            self.unported.push(name);
        }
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
        if self.history.is_some() {
            // CTRL-P and CTRL-N walk through the history unless they were given something to do
            for (key, kind) in [('p', Kind::PrevHistory), ('n', Kind::NextHistory)] {
                let trigger = bind::key(crate::keys::Code::Char(key), crate::keys::CTRL);
                self.binds.entry(trigger).or_insert_with(|| vec![bind::Action::new(kind)]);
            }
        }
        self.keymap = bind::merged(&self.binds);
        self.toggle_sort = self.binds.values().flatten().any(|a| a.kind == Kind::ToggleSort);
        if let Some(list) = self.keymap.get_mut(&Trigger::Event(bind::Event::Start)) {
            for action in list.extract_if(.., |a| matches!(a.kind, Kind::Reload | Kind::ReloadSync)) {
                self.start_reload = Some((action.arg, action.kind == Kind::ReloadSync));
            }
        }
    }

    /// The first thing bound that needs a part of fzf that is not there yet.
    pub fn unported_binding(&self) -> Option<String> {
        bind::unported(&self.binds)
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
        // the number after --multi or -m may stand alone
        let counted = name == "multi" && !negated && args.get(i).is_some_and(|a| !a.is_empty() && a.iter().all(u8::is_ascii_digit));
        let value: &[u8] = match (kind, glued) {
            (_, Some(v)) => v,
            _ if counted => {
                i += 1;
                &args[i - 1]
            }
            (Arg::Maybe, None) if name == "gap-line" => b"\0",
            // "--no-color" and its like take nothing
            (Arg::One, None) if !negated => {
                let next = args.get(i).ok_or_else(|| match name {
                    "bind" => "bind expression required".into(),
                    "expect" => "key names required".into(),
                    "toggle-sort" => "key name required".into(),
                    _ => format!("option requires an argument: {shown}"),
                })?;
                i += 1;
                next
            }
            _ => b"",
        };
        match name {
            "help" => return Ok(Some(HELP)),
            "version" => return Ok(Some(VERSION)),
            "bash" if !negated => return Ok(Some(script(include_str!("shell/key-bindings-and-completion.bash")))),
            "zsh" if !negated => return Ok(Some(script(include_str!("shell/key-bindings-and-completion.zsh")))),
            "fish" if !negated => return Ok(Some(script(include_str!("shell/key-bindings.fish")))),
            _ => opts.set(name, value, negated)?,
        }
        // the words that follow --walker-root are more directories to start from
        if name == "walker-root" && !negated {
            while let Some(more) = args.get(i).filter(|a| !a.is_empty() && !matches!(a[0], b'-' | b'+')) {
                opts.walker.roots.push(more.clone());
                i += 1;
            }
        }
    }
    Ok(None)
}

/// The shape of a border given by name; `--border` alone is rounded.
pub fn border_shape(name: &str) -> Result<Shape, String> {
    window::shape(name).ok_or_else(|| "invalid border style (expected: rounded|sharp|bold|block|thinblock|double|dashed|horizontal|vertical|top|bottom|left|right|line|inline|none)".into())
}

/// A shell script as it is printed: the caller adds the last newline.
fn script(text: &'static str) -> &'static str {
    text.strip_suffix('\n').unwrap_or(text)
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
