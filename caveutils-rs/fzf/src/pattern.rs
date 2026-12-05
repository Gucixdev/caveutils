//! Items, field selection (`--nth`, `--with-nth`, `--delimiter`), the extended-search query language, ranking and the
//! multi-threaded search. Ported from `fzf/pattern.c`.

use std::borrow::Cow;
use std::ops::Range;

use crate::algo::{Kind, Needle, Scoring, Scratch, is_space, lower, normalize_char};
use crate::ansi;
use crate::opts::{Case, Crit, Delim, Field, Opts};

/// Decodes UTF-8 the way the C version does: every byte that is not part of a valid character becomes one U+FFFD.
pub fn decode_into(bytes: &[u8], out: &mut Vec<char>) {
    out.clear();
    for chunk in bytes.utf8_chunks() {
        out.extend(chunk.valid().chars());
        out.extend(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER));
    }
}

fn decode(bytes: &[u8]) -> Vec<char> {
    let mut out = Vec::new();
    decode_into(bytes, &mut out);
    out
}

/// The fields of a line, as ranges of characters. They partition the line; each keeps its trailing delimiter.
fn tokenize(bytes: &[u8], chars: &[char], delim: &Delim) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    match delim {
        // like awk: runs of blanks separate fields and stay at the end of the field before them
        Delim::Awk => {
            let (mut state, mut begin, mut end) = (0, 0, 0);
            for (i, &c) in chars.iter().enumerate() {
                let white = matches!(c, '\t' | ' ' | '\n');
                match state {
                    0 if !white => (state, begin, end) = (1, i, i + 1),
                    0 => {}
                    1 => {
                        end = i + 1;
                        if white {
                            state = 2;
                        }
                    }
                    _ if white => end = i + 1,
                    _ => {
                        out.push(begin..end);
                        (state, begin, end) = (1, i, i + 1);
                    }
                }
            }
            if begin < end {
                out.push(begin..end);
            }
        }
        Delim::Str(d) => {
            let (mut pos, mut start, mut chars_before) = (0, 0, 0);
            while !d.is_empty() && pos + d.len() <= bytes.len() {
                if bytes[pos..pos + d.len()] == d[..] {
                    pos += d.len();
                    let n = decode(&bytes[start..pos]).len();
                    out.push(chars_before..chars_before + n);
                    chars_before += n;
                    start = pos;
                } else {
                    pos += 1;
                }
            }
            out.push(chars_before..chars.len());
        }
    }
    out
}

/// One merged range of characters per requested field.
fn transform(tokens: &[Range<usize>], fields: &[Field]) -> Vec<Range<usize>> {
    let n = tokens.len() as i64;
    let from_end = |k: i64| if k < 0 { k + n + 1 } else { k };
    fields
        .iter()
        .map(|&Field { begin, end }| {
            let (b, e) = match (begin, end) {
                (0, 0) => (1, n),
                (b, e) if b == e => (from_end(b), from_end(b)),
                (0, e) => (1, from_end(e)),
                (b, 0) => (from_end(b), n),
                (b, e) => (from_end(b), from_end(e)),
            };
            let (b, e) = (b.max(1), e.min(n));
            if b > e { 0..0 } else { tokens[b as usize - 1].start..tokens[e as usize - 1].end }
        })
        .collect()
}

pub struct Item<'a> {
    /// The line as it was read; this is what gets printed.
    pub orig: &'a [u8],
    /// What is matched: `--with-nth` applied, escape codes removed.
    text: Cow<'a, [u8]>,
    /// Length without the surrounding blanks, in characters.
    trim: u16,
}

impl<'a> Item<'a> {
    pub fn new(opts: &Opts, line: &'a [u8]) -> Item<'a> {
        let mut text: Cow<'a, [u8]> = Cow::Borrowed(line);
        if !opts.with_nth.is_empty() {
            let chars = decode(line);
            let tokens = tokenize(line, &chars, &opts.delim);
            let joined: String = transform(&tokens, &opts.with_nth).into_iter().flat_map(|r| chars[r].iter()).collect();
            text = Cow::Owned(joined.into_bytes());
        }
        if opts.ansi && text.contains(&0x1b) {
            text = Cow::Owned(ansi::strip(&text));
        }
        // trailing blanks are not part of a transformed line
        if !opts.with_nth.is_empty() {
            let keep = text.len() - text.iter().rev().take_while(|&&b| b == b' ' || b == b'\t').count();
            text.to_mut().truncate(keep);
        }
        let chars = decode(&text);
        let lead = chars.iter().take_while(|&&c| is_space(c)).count();
        let trail = chars[lead..].iter().rev().take_while(|&&c| is_space(c)).count();
        let trim = (chars.len() - lead - trail).min(u16::MAX as usize) as u16;
        Item { orig: line, text, trim }
    }
}

struct Term {
    kind: Kind,
    inverse: bool,
    case_sensitive: bool,
    normalize: bool,
    chars: Vec<char>,
}

pub struct Pattern<'o> {
    opts: &'o Opts,
    scoring: Scoring,
    /// Terms that all have to match; inside one set any term will do. Without extended search: one set of one term.
    sets: Vec<Vec<Term>>,
    sortable: bool,
}

#[derive(Default)]
struct Work {
    scratch: Scratch,
    chars: Vec<char>,
}

fn smart_case(case: Case, chars: &[char]) -> bool {
    match case {
        Case::Respect => true,
        Case::Ignore => false,
        Case::Smart => chars.iter().any(|&c| lower(c) != c),
    }
}

/// A term asks for accents when it has them; otherwise accents in the text are ignored.
fn can_normalize(wanted: bool, chars: &[char]) -> bool {
    wanted && chars.iter().all(|&c| normalize_char(c) == c)
}

/// Splits on runs of blanks; `\ ` keeps a blank inside a term.
fn split_terms(query: &[char]) -> Vec<Vec<char>> {
    let mut out = Vec::new();
    let mut term = Vec::new();
    let mut it = query.iter().copied().peekable();
    while let Some(c) = it.next() {
        if c == '\\' && it.peek() == Some(&' ') {
            it.next();
            term.push(' ');
        } else if c == ' ' {
            if !term.is_empty() {
                out.push(std::mem::take(&mut term));
            }
        } else {
            term.push(if c == '\t' { ' ' } else { c });
        }
    }
    if !term.is_empty() {
        out.push(term);
    }
    out
}

fn parse_extended(opts: &Opts, query: &[char]) -> (Vec<Vec<Term>>, bool) {
    // leading blanks do not count, nor do trailing ones unless escaped
    let mut q = &query[query.iter().take_while(|&&c| c == ' ').count()..];
    while q.last() == Some(&' ') && !(q.len() > 1 && q[q.len() - 2] == '\\') {
        q = &q[..q.len() - 1];
    }
    let (mut sets, mut set): (Vec<Vec<Term>>, Vec<Term>) = (Vec::new(), Vec::new());
    let (mut switch_set, mut after_bar, mut sortable) = (false, false, false);
    for mut token in split_terms(q) {
        let case_sensitive = smart_case(opts.case, &token);
        if !case_sensitive {
            token.iter_mut().for_each(|c| *c = lower(*c));
        }
        if !set.is_empty() && !after_bar && token == ['|'] {
            switch_set = false;
            after_bar = true;
            continue;
        }
        after_bar = false;
        let mut kind = if opts.fuzzy { Kind::Fuzzy } else { Kind::Exact };
        let mut w = &token[..];
        let mut inverse = false;
        if w.first() == Some(&'!') {
            inverse = true;
            kind = Kind::Exact;
            w = &w[1..];
        }
        if w != ['$'] && w.last() == Some(&'$') {
            kind = Kind::Suffix;
            w = &w[..w.len() - 1];
        }
        if w.len() > 2 && w[0] == '\'' && w[w.len() - 1] == '\'' {
            kind = Kind::Boundary;
            w = &w[1..w.len() - 1];
        } else if w.first() == Some(&'\'') {
            kind = if opts.fuzzy && !inverse { Kind::Exact } else { Kind::Fuzzy };
            w = &w[1..];
        } else if w.first() == Some(&'^') {
            kind = if kind == Kind::Suffix { Kind::Equal } else { Kind::Prefix };
            w = &w[1..];
        }
        if w.is_empty() {
            continue;
        }
        if switch_set {
            sets.push(std::mem::take(&mut set));
        }
        let normalize = can_normalize(opts.normalize, w);
        if kind == Kind::Fuzzy && opts.algo_v1 {
            kind = Kind::FuzzyV1;
        }
        set.push(Term { kind, inverse, case_sensitive, normalize, chars: w.to_vec() });
        switch_set = true;
        sortable |= !inverse;
    }
    if !set.is_empty() {
        sets.push(set);
    }
    (sets, sortable)
}

fn clamp16(v: i64) -> u16 {
    v.clamp(0, u16::MAX as i64) as u16
}

impl<'o> Pattern<'o> {
    pub fn new(opts: &'o Opts, query: &[u8]) -> Pattern<'o> {
        let mut chars = decode(query);
        let (sets, sortable) = if opts.extended {
            parse_extended(opts, &chars)
        } else if chars.is_empty() {
            (Vec::new(), true)
        } else {
            let case_sensitive = smart_case(opts.case, &chars);
            if !case_sensitive {
                chars.iter_mut().for_each(|c| *c = lower(*c));
            }
            let normalize = can_normalize(opts.normalize, &chars);
            let kind = match (opts.fuzzy, opts.algo_v1) {
                (false, _) => Kind::Exact,
                (true, false) => Kind::Fuzzy,
                (true, true) => Kind::FuzzyV1,
            };
            (vec![vec![Term { kind, inverse: false, case_sensitive, normalize, chars }]], true)
        };
        Pattern { opts, scoring: Scoring::new(opts.scheme), sets, sortable }
    }

    /// The parts of a line that are searched: all of it, or the `--nth` fields of it.
    fn fields(&self, text: &[u8], chars: &[char]) -> Vec<Range<usize>> {
        let tokens = tokenize(text, chars, &self.opts.delim);
        let mut fields = transform(&tokens, &self.opts.nth);
        // drop the delimiter after the last field, so that a suffix match can work
        if let (Delim::Str(d), Some(last)) = (&self.opts.delim, fields.last_mut()) {
            let d = decode(d);
            if chars[last.clone()].ends_with(&d) {
                last.end -= d.len();
            }
        }
        fields
    }

    /// The rank of a matching item (smaller is better), or None when it does not match.
    fn rank(&self, item: &Item, work: &mut Work) -> Option<u64> {
        decode_into(&item.text, &mut work.chars);
        let chars = &work.chars[..];
        let whole = [0..chars.len()];
        let chosen;
        let fields: &[Range<usize>] = if self.opts.nth.is_empty() {
            &whole
        } else {
            chosen = self.fields(&item.text, chars);
            &chosen
        };
        let mut score = 0;
        // the span of the match: first start, first end, last end
        let (mut min_begin, mut min_end, mut max_end) = (usize::MAX, usize::MAX, 0);
        for set in &self.sets {
            let mut matched = false;
            let (mut begin, mut end, mut points) = (0, 0, 0);
            for term in set {
                let needle = Needle { chars: &term.chars, case_sensitive: term.case_sensitive, normalize: term.normalize };
                let hit = fields.iter().find_map(|f| {
                    let m = self.scoring.run(term.kind, self.opts.forward, &chars[f.clone()], needle, self.opts.trace, &mut work.scratch)?;
                    Some((m.start + f.start, m.end + f.start, m.score))
                });
                match hit {
                    Some(_) if term.inverse => {}
                    Some(h) => {
                        (begin, end, points) = h;
                        matched = true;
                        break;
                    }
                    None if term.inverse => {
                        (begin, end, points) = (0, 0, 0);
                        matched = true;
                    }
                    None => {}
                }
            }
            if !matched {
                return None;
            }
            score += points;
            if begin < end {
                min_begin = min_begin.min(begin);
                min_end = min_end.min(end);
                max_end = max_end.max(end);
            }
        }
        let valid = min_begin != usize::MAX;
        let first_word = || chars.iter().enumerate().find(|&(i, &c)| i == min_begin || !is_space(c)).map_or(chars.len().saturating_sub(1), |(i, _)| i);
        let mut key = 0u64;
        for (n, crit) in self.opts.criteria.iter().enumerate() {
            let value = match crit {
                Crit::Score => u16::MAX - clamp16(score as i64),
                Crit::Length => item.trim,
                Crit::Chunk if valid => {
                    let begin = (1..=min_begin).rev().find(|&b| is_space(chars[b - 1])).unwrap_or(0);
                    let end = (max_end..chars.len()).find(|&e| is_space(chars[e])).unwrap_or(chars.len());
                    clamp16((end - begin) as i64)
                }
                Crit::Pathname if valid => {
                    let last = chars.iter().rposition(|&c| c == '/' || c == '\\').map_or(-1, |i| i as i64);
                    if last <= min_begin as i64 { clamp16(min_begin as i64 - last) } else { u16::MAX }
                }
                Crit::Begin if valid => clamp16(min_end as i64 - first_word() as i64),
                Crit::End if valid => clamp16(65535 - 65535 * (max_end as i64 - first_word() as i64) / (item.trim as i64 + 1)),
                _ => u16::MAX,
            };
            key |= (value as u64) << (48 - 16 * n);
        }
        Some(key)
    }

    /// The indices of the matching items in the order they are to be shown.
    pub fn search(&self, items: &[Item]) -> Vec<usize> {
        let threads = if items.len() < 2000 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(16) };
        let per = items.len().div_ceil(threads).max(1);
        let one = |base: usize, part: &[Item]| {
            let mut work = Work::default();
            part.iter().enumerate().filter_map(|(i, item)| Some((self.rank(item, &mut work)?, base + i))).collect::<Vec<_>>()
        };
        let mut hits: Vec<(u64, usize)> = if threads == 1 {
            one(0, items)
        } else {
            std::thread::scope(|s| {
                let jobs: Vec<_> = items.chunks(per).enumerate().map(|(n, part)| s.spawn(move || one(n * per, part))).collect();
                jobs.into_iter().flat_map(|j| j.join().expect("a search thread failed")).collect()
            })
        };
        let tac = self.opts.tac;
        if self.opts.sort && !self.sets.is_empty() && self.sortable {
            hits.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| if tac { b.1.cmp(&a.1) } else { a.1.cmp(&b.1) }));
        } else if tac {
            hits.reverse();
        }
        hits.into_iter().map(|h| h.1).collect()
    }
}
