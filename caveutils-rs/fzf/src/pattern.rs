//! Field selection (`--nth`, `--with-nth`, `--delimiter`), the extended-search query language and the rank of a line.
//! Ported from `fzf/pattern.c`.

use std::ops::Range;

use crate::algo::{Kind, Needle, Scoring, Scratch, Sym, has_subsequence, is_space, leading_spaces, lower, normalize_char, trailing_spaces};
use crate::ansi::{self, Span};
use crate::opts::{Case, Crit, Delim, Field, Opts, Part};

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
pub fn tokenize<S: Sym>(bytes: &[u8], chars: &[S], delim: &Delim) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    match delim {
        // like awk: runs of blanks separate fields and stay at the end of the field before them
        Delim::Awk => {
            let (mut state, mut begin, mut end) = (0, 0, 0);
            for (i, &c) in chars.iter().enumerate() {
                let white = matches!(c.ch(), '\t' | ' ' | '\n');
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
                    let n = S::count(&bytes[start..pos]);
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
pub fn transform(tokens: &[Range<usize>], fields: &[Field]) -> Vec<Range<usize>> {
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

struct Term {
    kind: Kind,
    inverse: bool,
    case_sensitive: bool,
    normalize: bool,
    chars: Vec<char>,
}

impl Term {
    fn needle(&self) -> Needle<'_> {
        Needle { chars: &self.chars, case_sensitive: self.case_sensitive, normalize: self.normalize }
    }
}

pub struct Pattern<'o> {
    opts: &'o Opts,
    scoring: Scoring,
    /// Terms that all have to match; inside one set any term will do. Without extended search: one set of one term.
    sets: Vec<Vec<Term>>,
    sortable: bool,
}

/// Memory a search thread reuses from line to line.
#[derive(Default)]
pub struct Work {
    scratch: Scratch,
    chars: Vec<char>,
    shown: Vec<u8>,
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

    /// Whether there is nothing to look for, so that every line matches.
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    /// The text of a line as the interface shows it (the same as what is matched), and its colours.
    pub fn display(&self, line: &[u8], out: &mut Vec<u8>) -> Vec<Span> {
        out.clear();
        if self.opts.with_nth.is_empty() {
            out.extend_from_slice(line);
        } else {
            let chars = decode(line);
            let tokens = tokenize(line, &chars, &self.opts.delim);
            let joined: String = transform(&tokens, &self.opts.with_nth).into_iter().flat_map(|r| chars[r].iter()).collect();
            out.extend_from_slice(joined.as_bytes());
        }
        let mut spans = Vec::new();
        if self.opts.ansi && out.contains(&0x1b) {
            (*out, spans) = ansi::extract(out);
        }
        if !self.opts.with_nth.is_empty() {
            while matches!(out.last(), Some(b' ' | b'\t')) {
                out.pop();
            }
        }
        spans
    }

    /// What is printed for a chosen line, the `index`th of the input: the line itself or its `--accept-nth` parts.
    pub fn accepted(&self, line: &[u8], index: usize, out: &mut Vec<u8>) {
        let stripped;
        let line = if self.opts.ansi && line.contains(&0x1b) {
            stripped = ansi::strip(line);
            &stripped[..]
        } else {
            line
        };
        if self.opts.accept_nth.is_empty() {
            out.extend_from_slice(line);
            return;
        }
        let chars = decode(line);
        let tokens = tokenize(line, &chars, &self.opts.delim);
        for part in &self.opts.accept_nth {
            match part {
                Part::Text(text) => out.extend_from_slice(text),
                Part::Index => out.extend_from_slice(index.to_string().as_bytes()),
                Part::Fields(fields) => {
                    let joined: String = transform(&tokens, fields).into_iter().flat_map(|r| chars[r].iter()).collect();
                    let trimmed = match &self.opts.delim {
                        Delim::Awk => joined.trim_end_matches([' ', '\t', '\n']).as_bytes(),
                        Delim::Str(d) => joined.as_bytes().strip_suffix(&d[..]).unwrap_or(joined.as_bytes()),
                    };
                    out.extend_from_slice(trimmed);
                }
            }
        }
    }

    /// The characters of a shown text that matched, in order, into `out`. Returns where the last match ends.
    pub fn positions(&self, text: &[u8], work: &mut Work, out: &mut Vec<usize>) -> usize {
        out.clear();
        if self.sets.is_empty() {
            return 0;
        }
        let Work { scratch, chars, .. } = work;
        decode_into(text, chars);
        let chars = &chars[..];
        let whole = [0..chars.len()];
        let chosen;
        let fields: &[Range<usize>] = if self.opts.nth.is_empty() {
            &whole
        } else {
            chosen = self.fields(text, chars);
            &chosen
        };
        let mut last = 0;
        for set in &self.sets {
            for term in set.iter().filter(|t| !t.inverse) {
                let end = fields.iter().find_map(|f| {
                    let before = out.len();
                    let m = self.scoring.positions(term.kind, self.opts.forward, &chars[f.clone()], term.needle(), scratch, out)?;
                    out[before..].iter_mut().for_each(|p| *p += f.start);
                    Some(m.end + f.start)
                });
                if let Some(end) = end {
                    last = last.max(end);
                    break;
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        last
    }

    /// Whether results are to be put in order of rank.
    pub fn sorts(&self) -> bool {
        self.opts.sort && !self.sets.is_empty() && self.sortable
    }

    /// The parts of a line that are searched: all of it, or the `--nth` fields of it.
    fn fields<S: Sym>(&self, text: &[u8], chars: &[S]) -> Vec<Range<usize>> {
        let tokens = tokenize(text, chars, &self.opts.delim);
        let mut fields = transform(&tokens, &self.opts.nth);
        // drop the delimiter after the last field, so that a suffix match can work
        if let (Delim::Str(d), Some(last)) = (&self.opts.delim, fields.last_mut()) {
            let d = decode(d);
            let field = &chars[last.clone()];
            if field.len() >= d.len() && field[field.len() - d.len()..].iter().map(|c| c.ch()).eq(d.iter().copied()) {
                last.end -= d.len();
            }
        }
        fields
    }

    /// What is matched of a line when that is not the line itself: `--with-nth` applied, escape codes removed.
    fn shown(&self, line: &[u8], out: &mut Vec<u8>) {
        out.clear();
        if self.opts.with_nth.is_empty() {
            out.extend_from_slice(line);
        } else {
            let chars = decode(line);
            let tokens = tokenize(line, &chars, &self.opts.delim);
            let joined: String = transform(&tokens, &self.opts.with_nth).into_iter().flat_map(|r| chars[r].iter()).collect();
            out.extend_from_slice(joined.as_bytes());
        }
        if self.opts.ansi && out.contains(&0x1b) {
            *out = ansi::strip(out);
        }
        // trailing blanks are not part of a transformed line
        if !self.opts.with_nth.is_empty() {
            while matches!(out.last(), Some(b' ' | b'\t')) {
                out.pop();
            }
        }
    }

    /// The rank of a line (smaller is better), or None when it does not match.
    pub fn rank(&self, line: &[u8], work: &mut Work) -> Option<u64> {
        if self.sets.is_empty() {
            return Some(0);
        }
        let Work { scratch, chars, shown } = work;
        let text = if !self.opts.with_nth.is_empty() || (self.opts.ansi && line.contains(&0x1b)) {
            self.shown(line, shown);
            &shown[..]
        } else {
            line
        };
        if text.is_ascii() {
            // most lines fail here, before anything is scored
            let possible = self.sets.iter().all(|set| set.iter().any(|t| t.inverse || has_subsequence(text, t.needle())));
            if possible { self.rank_text(text, text, scratch) } else { None }
        } else {
            decode_into(text, chars);
            self.rank_text(text, &chars[..], scratch)
        }
    }

    fn rank_text<S: Sym>(&self, text: &[u8], chars: &[S], scratch: &mut Scratch) -> Option<u64> {
        let whole = [0..chars.len()];
        let chosen;
        let fields: &[Range<usize>] = if self.opts.nth.is_empty() {
            &whole
        } else {
            chosen = self.fields(text, chars);
            &chosen
        };
        let mut score = 0;
        // the span of the match: first start, first end, last end
        let (mut min_begin, mut min_end, mut max_end) = (usize::MAX, usize::MAX, 0);
        for set in &self.sets {
            let mut matched = false;
            let (mut begin, mut end, mut points) = (0, 0, 0);
            for term in set {
                let needle = term.needle();
                let hit = fields.iter().find_map(|f| {
                    let m = self.scoring.run(term.kind, self.opts.forward, &chars[f.clone()], needle, self.opts.trace, scratch)?;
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
        let first_word = || chars.iter().enumerate().find(|&(i, c)| i == min_begin || !is_space(c.ch())).map_or(chars.len().saturating_sub(1), |(i, _)| i);
        // the length of the line without the surrounding blanks
        let trim = || {
            let lead = leading_spaces(chars);
            (chars.len() - lead - trailing_spaces(&chars[lead..])).min(u16::MAX as usize) as u16
        };
        let mut key = 0u64;
        for (n, crit) in self.opts.criteria.iter().enumerate() {
            let value = match crit {
                Crit::Score => u16::MAX - clamp16(score as i64),
                Crit::Length => trim(),
                Crit::Chunk if valid => {
                    let begin = (1..=min_begin).rev().find(|&b| is_space(chars[b - 1].ch())).unwrap_or(0);
                    let end = (max_end..chars.len()).find(|&e| is_space(chars[e].ch())).unwrap_or(chars.len());
                    clamp16((end - begin) as i64)
                }
                Crit::Pathname if valid => {
                    let last = chars.iter().rposition(|c| matches!(c.ch(), '/' | '\\')).map_or(-1, |i| i as i64);
                    if last <= min_begin as i64 { clamp16(min_begin as i64 - last) } else { u16::MAX }
                }
                Crit::Begin if valid => clamp16(min_end as i64 - first_word() as i64),
                Crit::End if valid => clamp16(65535 - 65535 * (max_end as i64 - first_word() as i64) / (trim() as i64 + 1)),
                _ => u16::MAX,
            };
            key |= (value as u64) << (48 - 16 * n);
        }
        Some(key)
    }
}
