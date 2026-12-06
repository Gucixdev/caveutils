//! Field selection (`--nth`, `--with-nth`, `--delimiter`), the extended-search query language and the rank of a line.
//! Ported from `fzf/pattern.c`.

use std::ops::Range;

use crate::algo::{Kind, Needle, Scoring, Scratch, Sym, fold, has_subsequence, is_space, leading_spaces, lower, normalize_char, trailing_spaces};
use crate::ansi::{self, Span};
use crate::opts::{Case, Crit, Delim, Field, Opts, Part};
use crate::typo::{Loose, Near};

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
        Delim::Regex(regex) => {
            // each field runs to the end of a delimiter, and the rest of the line is the last
            let mut begin = 0;
            for (_, end) in regex.find_all(chars) {
                out.push(begin..end);
                begin = end;
            }
            if begin < chars.len() {
                out.push(begin..chars.len());
            }
        }
    }
    out
}

/// How many characters at the end of a field are its delimiter.
pub fn trailing<S: Sym>(delim: &Delim, field: &[S]) -> usize {
    match delim {
        Delim::Awk => 0,
        Delim::Str(d) => {
            let d = decode(d);
            if field.len() >= d.len() && field[field.len() - d.len()..].iter().map(|c| c.ch()).eq(d.iter().copied()) { d.len() } else { 0 }
        }
        Delim::Regex(regex) => match regex.find_all(field).last() {
            Some(&(start, end)) if end == field.len() => end - start,
            _ => 0,
        },
    }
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
    /// With `--typos`, for a word written without any of the signs: how else it may be found.
    loose: Option<Loose>,
}

impl Term {
    fn needle(&self) -> Needle<'_> {
        Needle { chars: &self.chars, case_sensitive: self.case_sensitive, normalize: self.normalize }
    }

    /// Where a field of the line comes closest to the word, when the word may have mistakes.
    fn near<S: Sym>(&self, chars: &[S], fields: &[Range<usize>]) -> Option<(&Loose, Near, usize)> {
        let loose = self.loose.as_ref()?;
        let needle = self.needle();
        let found = fields.iter().filter_map(|f| Some((loose.find(f.len(), |i| fold(chars[f.start + i].ch(), needle))?, f.start)));
        found.min_by_key(|(near, _)| near.errors).map(|(near, from)| (loose, near, from))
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
        // only a word written without any of the signs may be found with mistakes
        let loose = (opts.typos && w.len() == token.len()).then(|| Loose::new(w)).flatten();
        set.push(Term { kind, inverse, case_sensitive, normalize, chars: w.to_vec(), loose });
        switch_set = true;
        sortable |= !inverse;
    }
    if !set.is_empty() {
        sets.push(set);
    }
    (sets, sortable)
}

/// What one mistake takes off the score of a word.
const MISTAKE: i32 = 8;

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
            let loose = opts.typos.then(|| Loose::new(&chars)).flatten();
            (vec![vec![Term { kind, inverse: false, case_sensitive, normalize, chars, loose }]], true)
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
        if self.opts.transforms() {
            self.transformed(line, out);
        } else {
            out.extend_from_slice(line);
        }
        let mut spans = Vec::new();
        if self.opts.ansi && out.contains(&0x1b) {
            (*out, spans) = ansi::extract(out);
        }
        if self.opts.transforms() {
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
        self.fill(&self.opts.accept_nth, &chars, &tokens, index, out);
    }

    /// What `--with-nth` makes of a line: the fields in order, or the template with its fields put in.
    fn transformed(&self, line: &[u8], out: &mut Vec<u8>) {
        let chars = decode(line);
        let tokens = tokenize(line, &chars, &self.opts.delim);
        match &self.opts.with_template {
            Some(parts) => self.fill(parts, &chars, &tokens, 0, out),
            None => {
                let joined: String = transform(&tokens, &self.opts.with_nth).into_iter().flat_map(|r| chars[r].iter()).collect();
                out.extend_from_slice(joined.as_bytes());
            }
        }
    }

    /// Writes the parts of a template, each field without the delimiter that ends it.
    fn fill(&self, parts: &[Part], chars: &[char], tokens: &[Range<usize>], index: usize, out: &mut Vec<u8>) {
        for part in parts {
            match part {
                Part::Text(text) => out.extend_from_slice(text),
                Part::Index => out.extend_from_slice(index.to_string().as_bytes()),
                Part::Fields(fields) => {
                    let joined: String = transform(tokens, fields).into_iter().flat_map(|r| chars[r].iter()).collect();
                    let trimmed = match &self.opts.delim {
                        Delim::Awk => joined.trim_end_matches([' ', '\t', '\n']).as_bytes(),
                        Delim::Str(d) => joined.as_bytes().strip_suffix(&d[..]).unwrap_or(joined.as_bytes()),
                        Delim::Regex(_) => {
                            let field: Vec<char> = joined.chars().collect();
                            let cut = trailing(&self.opts.delim, &field);
                            &joined.as_bytes()[..joined.len() - field[field.len() - cut..].iter().map(|c| c.len_utf8()).sum::<usize>()]
                        }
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
                let before = out.len();
                let mut hit = fields.iter().find_map(|f| {
                    let m = self.scoring.positions(term.kind, self.opts.forward, &chars[f.clone()], term.needle(), scratch, out)?;
                    out[before..].iter_mut().for_each(|p| *p += f.start);
                    Some((m.end + f.start, m.score))
                });
                if let Some((loose, near, from)) = term.near(chars, fields) {
                    let points = self.near_points(term, chars, &near, from);
                    if hit.is_none_or(|(_, score)| points > score) {
                        out.truncate(before);
                        loose.align(near.end, &|i| fold(chars[from + i].ch(), term.needle()), |p| out.push(from + p));
                        hit = Some((from + near.end, points));
                    }
                }
                if let Some((end, _)) = hit {
                    last = last.max(end);
                    break;
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        last
    }

    /// Whether a word of it may be found with mistakes. A longer query may then match lines a shorter one did not.
    pub fn forgives(&self) -> bool {
        self.sets.iter().flatten().any(|t| t.loose.is_some())
    }

    /// What a word found with mistakes scores: as the characters that are right would in one piece, less what the
    /// mistakes cost. Above characters of the word strewn over a line, below the word written right.
    fn near_points<S: Sym>(&self, term: &Term, chars: &[S], near: &Near, from: usize) -> i32 {
        self.scoring.in_one_piece(chars, from + near.start, term.chars.len() - near.errors) - MISTAKE * near.errors as i32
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
        if let Some(last) = fields.last_mut() {
            last.end -= trailing(&self.opts.delim, &chars[last.clone()]);
        }
        fields
    }

    /// What is matched of a line when that is not the line itself: `--with-nth` applied, escape codes removed.
    fn shown(&self, line: &[u8], out: &mut Vec<u8>) {
        out.clear();
        if self.opts.transforms() {
            self.transformed(line, out);
        } else {
            out.extend_from_slice(line);
        }
        if self.opts.ansi && out.contains(&0x1b) {
            *out = ansi::strip(out);
        }
        // trailing blanks are not part of a transformed line
        if self.opts.transforms() {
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
        let text = if self.opts.transforms() || (self.opts.ansi && line.contains(&0x1b)) {
            self.shown(line, shown);
            &shown[..]
        } else {
            line
        };
        if text.is_ascii() {
            // most lines fail here, before anything is scored
            let possible = self.sets.iter().all(|set| set.iter().any(|t| t.inverse || t.loose.is_some() || has_subsequence(text, t.needle())));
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
                // of the two ways to find a word the better one counts
                let near = term.near(chars, fields).map(|(_, near, from)| (from + near.start, from + near.end, self.near_points(term, chars, &near, from)));
                let hit = match (hit, near) {
                    (Some(written), Some(near)) => Some(if near.2 > written.2 { near } else { written }),
                    (written, near) => written.or(near),
                };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opts::{Parsed, parse};

    /// What is drawn highlighted: the characters of the way the word was found.
    #[test]
    fn a_word_with_a_mistake_highlights_where_it_was_found() {
        let Ok(Parsed::Run(opts)) = parse(None, ["--typos".into()].into_iter()) else { panic!("--typos") };
        for (query, line, want) in [
            ("laucnher", "src/launcher.rs", "src/LAUNCHER.rs"),
            ("lanncher", "src/launcher.rs", "src/LAuNCHER.rs"),
            // the better of the two ways counts: this line also holds the characters in order, strewn
            ("launch", "xlxaxuxnxcxxxh launcx", "xlxaxuxnxcxxxh LAUNCx"),
            // characters in order that each begin a word score higher
            ("launch", "l.a.u.n.c.x.x.h launcx", "L.A.U.N.C.x.x.H launcx"),
            ("launch rs", "launch.rs", "LAUNCH.RS"),
            ("wnidow", "żółty window", "żółty WINDOW"),
        ] {
            let pattern = Pattern::new(&opts, query.as_bytes());
            let mut places = Vec::new();
            pattern.positions(line.as_bytes(), &mut Work::default(), &mut places);
            let shown: String = line.chars().enumerate().map(|(i, c)| if places.contains(&i) { c.to_ascii_uppercase() } else { c }).collect();
            assert_eq!(shown, want, "{query}");
        }
    }
}
