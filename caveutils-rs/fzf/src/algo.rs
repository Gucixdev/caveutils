//! The matching algorithms, ported from `fzf/algo.c`: the scoring scheme of fzf's FuzzyMatchV2 (an alignment with
//! word-boundary / camelCase / consecutive bonuses and gap penalties), the greedy V1 fallback and the exact, boundary,
//! prefix, suffix and equal matchers.

use crate::normtab::NORM;
use crate::scan::find2;

// classes of characters; the order matters: everything from NONWORD down to WHITE ends a word
const WHITE: usize = 0;
const NONWORD: usize = 1;
const DELIM: usize = 2;
const LOWER: usize = 3;
const UPPER: usize = 4;
const LETTER: usize = 5;
const NUMBER: usize = 6;

const SCORE_MATCH: i32 = 16;
const GAP_START: i32 = -3;
const GAP_EXT: i32 = -1;
const BONUS_BOUNDARY: i32 = SCORE_MATCH / 2;
const BONUS_NONWORD: i32 = SCORE_MATCH / 2;
const BONUS_CAMEL123: i32 = BONUS_BOUNDARY + GAP_EXT;
const BONUS_CONSECUTIVE: i32 = -(GAP_START + GAP_EXT);
const BONUS_FIRST_MULT: i32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scheme {
    Default,
    Path,
    History,
}

/// The tables that depend on `--scheme`.
pub struct Scoring {
    bonus_white: i32,
    initial_class: usize,
    ascii: [u8; 128],
    matrix: [[i16; 7]; 7],
}

#[derive(Clone, Copy)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub score: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fuzzy,
    FuzzyV1,
    Exact,
    Boundary,
    Prefix,
    Suffix,
    Equal,
}

/// One term as the matchers see it.
#[derive(Clone, Copy)]
pub struct Needle<'a> {
    pub chars: &'a [char],
    pub case_sensitive: bool,
    pub normalize: bool,
}

/// A character of the text. A line of plain ASCII is searched as the bytes it is; any other line is decoded first.
pub trait Sym: Copy {
    fn ch(self) -> char;
    /// The first place in `t` that folds to `pc`.
    fn find(t: &[Self], n: Needle, pc: char) -> Option<usize>;
    /// How many characters a piece of the line holds.
    fn count(bytes: &[u8]) -> usize;
}

impl Sym for u8 {
    #[inline]
    fn ch(self) -> char {
        self as char
    }
    #[inline]
    fn find(t: &[u8], n: Needle, pc: char) -> Option<usize> {
        if !pc.is_ascii() {
            return None;
        }
        let a = pc as u8;
        let b = if n.case_sensitive { a } else { a.to_ascii_uppercase() };
        // a pattern is lowercased unless case matters, so an upper case letter in it matches nothing then
        if !n.case_sensitive && a.is_ascii_uppercase() { None } else { find2(t, a, b) }
    }
    fn count(bytes: &[u8]) -> usize {
        bytes.len()
    }
}

impl Sym for char {
    #[inline]
    fn ch(self) -> char {
        self
    }
    fn find(t: &[char], n: Needle, pc: char) -> Option<usize> {
        t.iter().position(|&c| fold(c, n) == pc)
    }
    fn count(bytes: &[u8]) -> usize {
        bytes.utf8_chunks().map(|c| c.valid().chars().count() + c.invalid().len()).sum()
    }
}

/// Whether the characters of the term occur in this order. Nothing can match without that.
#[inline]
pub fn has_subsequence<S: Sym>(mut t: &[S], n: Needle) -> bool {
    n.chars.iter().all(|&pc| match S::find(t, n, pc) {
        Some(i) => {
            t = &t[i + 1..];
            true
        }
        None => false,
    })
}

/// Above this many cells (line length times pattern length) the greedy matcher is used, as in the original fzf (the size
/// of its scratch memory); the answer depends on it, not only the speed.
const SLAB: usize = 100 * 1024;

/// Memory of the fuzzy matcher, one per thread.
#[derive(Default)]
pub struct Scratch {
    h0: Vec<i16>,
    c0: Vec<i16>,
    bonus: Vec<i16>,
    first: Vec<usize>,
    text: Vec<char>,
    h: Vec<i16>,
    c: Vec<i16>,
}

pub fn lower(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r' | '\u{85}' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}')
}

pub fn normalize_char(c: char) -> char {
    if c < NORM[0].0 {
        return c;
    }
    NORM.binary_search_by_key(&c, |e| e.0).map_or(c, |i| NORM[i].1)
}

#[inline]
pub fn fold(mut c: char, n: Needle) -> char {
    if !n.case_sensitive {
        c = lower(c);
    }
    if n.normalize && !c.is_ascii() {
        c = normalize_char(c);
    }
    c
}

pub fn leading_spaces<S: Sym>(t: &[S]) -> usize {
    t.iter().take_while(|c| is_space(c.ch())).count()
}

pub fn trailing_spaces<S: Sym>(t: &[S]) -> usize {
    t.iter().rev().take_while(|c| is_space(c.ch())).count()
}

/// The window of the text that can hold a match: from one before the first occurrence of the first pattern character to
/// the last occurrence of the last one. None when a pattern character is missing.
fn window<S: Sym>(t: &[S], n: Needle) -> Option<(usize, usize)> {
    let (mut first, mut idx, mut last) = (0, 0, 0);
    let mut pc = '\0';
    for (p, &c) in n.chars.iter().enumerate() {
        pc = c;
        idx += S::find(&t[idx..], n, pc)?;
        if p == 0 && idx > 0 {
            first = idx - 1;
        }
        last = idx;
        idx += 1;
    }
    let end = (last + 1..t.len()).rev().find(|&i| fold(t[i].ch(), n) == pc).map_or(last + 1, |i| i + 1);
    Some((first, end))
}

impl Scoring {
    pub fn new(scheme: Scheme) -> Scoring {
        let (bonus_white, bonus_delim, delims, initial_class) = match scheme {
            Scheme::Default => (BONUS_BOUNDARY + 2, BONUS_BOUNDARY + 1, "/,:;|", WHITE),
            Scheme::Path => (BONUS_BOUNDARY, BONUS_BOUNDARY + 1, "/", DELIM),
            Scheme::History => (BONUS_BOUNDARY, BONUS_BOUNDARY, "/,:;|", WHITE),
        };
        let mut ascii = [0u8; 128];
        for (i, slot) in ascii.iter_mut().enumerate() {
            let c = i as u8 as char;
            *slot = match c {
                'a'..='z' => LOWER,
                'A'..='Z' => UPPER,
                '0'..='9' => NUMBER,
                ' ' | '\t'..='\r' => WHITE,
                c if c != '\0' && delims.contains(c) => DELIM,
                _ => NONWORD,
            } as u8;
        }
        let mut matrix = [[0i16; 7]; 7];
        for (prev, row) in matrix.iter_mut().enumerate() {
            for (cls, slot) in row.iter_mut().enumerate() {
                let boundary = match prev {
                    WHITE if cls >= NONWORD => Some(bonus_white),
                    DELIM if cls >= NONWORD => Some(bonus_delim),
                    NONWORD if cls >= NONWORD => Some(BONUS_BOUNDARY),
                    _ => None,
                };
                let other = if (prev == LOWER && cls == UPPER) || (prev != NUMBER && cls == NUMBER) {
                    BONUS_CAMEL123
                } else if cls == NONWORD || cls == DELIM {
                    BONUS_NONWORD
                } else if cls == WHITE {
                    bonus_white
                } else {
                    0
                };
                *slot = boundary.unwrap_or(other) as i16;
            }
        }
        Scoring { bonus_white, initial_class, ascii, matrix }
    }

    #[inline]
    fn class(&self, c: char) -> usize {
        if c.is_ascii() {
            self.ascii[c as usize] as usize
        } else if c.is_lowercase() {
            LOWER
        } else if c.is_uppercase() {
            UPPER
        } else if c.is_numeric() {
            NUMBER
        } else if c.is_alphabetic() {
            LETTER
        } else if is_space(c) {
            WHITE
        } else {
            NONWORD
        }
    }

    fn bonus_at<S: Sym>(&self, t: &[S], i: usize) -> i32 {
        if i == 0 { self.bonus_white } else { self.matrix[self.class(t[i - 1].ch())][self.class(t[i].ch())] as i32 }
    }

    /// What `length` matched characters in a row score, the first of them at `start`.
    pub fn in_one_piece<S: Sym>(&self, t: &[S], start: usize, length: usize) -> i32 {
        let first = self.bonus_at(t, start);
        let length = length as i32;
        SCORE_MATCH * length + first * BONUS_FIRST_MULT + first.max(BONUS_CONSECUTIVE) * (length - 1)
    }

    /// Runs one matcher. `trace` asks the fuzzy matcher to walk back to the exact first matched character; without it
    /// the start it reports is the first possible one.
    pub fn run<S: Sym>(&self, kind: Kind, forward: bool, t: &[S], n: Needle, trace: bool, sc: &mut Scratch) -> Option<Match> {
        match kind {
            Kind::Fuzzy => self.fuzzy_v2(forward, t, n, trace, sc, None),
            Kind::FuzzyV1 => self.fuzzy_v1(forward, t, n),
            Kind::Exact => self.exact(forward, false, t, n),
            Kind::Boundary => self.exact(forward, true, t, n),
            Kind::Prefix => self.prefix(t, n),
            Kind::Suffix => self.suffix(t, n),
            Kind::Equal => self.equal(t, n),
        }
    }

    /// Like `run`, and appends the places of the characters that matched, for drawing them.
    pub fn positions<S: Sym>(&self, kind: Kind, forward: bool, t: &[S], n: Needle, sc: &mut Scratch, out: &mut Vec<usize>) -> Option<Match> {
        let before = out.len();
        let m = match kind {
            Kind::Fuzzy => self.fuzzy_v2(forward, t, n, true, sc, Some(out))?,
            _ => self.run(kind, forward, t, n, false, sc)?,
        };
        // the other matchers, and the fuzzy one when it has nothing to walk back through
        if out.len() == before {
            let mut p = 0;
            for i in m.start..m.end {
                if p < n.chars.len() && fold(t[i].ch(), n) == n.chars[p] {
                    out.push(i);
                    p += 1;
                }
            }
        }
        Some(m)
    }

    fn score<S: Sym>(&self, t: &[S], n: Needle, start: usize, end: usize) -> i32 {
        let m = n.chars.len();
        let (mut p, mut score, mut consecutive, mut first_bonus, mut in_gap) = (0, 0, 0, 0, false);
        let mut prev = if start > 0 { self.class(t[start - 1].ch()) } else { self.initial_class };
        for raw in t[start..end].iter().map(|c| c.ch()) {
            let cls = self.class(raw);
            if p < m && fold(raw, n) == n.chars[p] {
                score += SCORE_MATCH;
                let mut bonus = self.matrix[prev][cls] as i32;
                if consecutive == 0 {
                    first_bonus = bonus;
                } else {
                    if bonus >= BONUS_BOUNDARY && bonus > first_bonus {
                        first_bonus = bonus;
                    }
                    bonus = bonus.max(first_bonus).max(BONUS_CONSECUTIVE);
                }
                score += if p == 0 { bonus * BONUS_FIRST_MULT } else { bonus };
                in_gap = false;
                consecutive += 1;
                p += 1;
            } else {
                score += if in_gap { GAP_EXT } else { GAP_START };
                in_gap = true;
                consecutive = 0;
                first_bonus = 0;
            }
            prev = cls;
        }
        score
    }

    fn fuzzy_v1<S: Sym>(&self, forward: bool, t: &[S], n: Needle) -> Option<Match> {
        let (m, len) = (n.chars.len(), t.len());
        if m == 0 {
            return Some(Match { start: 0, end: 0, score: 0 });
        }
        window(t, n)?;
        let at = |i: usize| fold(t[if forward { i } else { len - i - 1 }].ch(), n);
        let pat = |p: usize| n.chars[if forward { p } else { m - p - 1 }];
        let (mut p, mut start, mut end) = (0, None, None);
        for i in 0..len {
            if at(i) == pat(p) {
                start.get_or_insert(i);
                p += 1;
                if p == m {
                    end = Some(i + 1);
                    break;
                }
            }
        }
        let (mut start, mut end) = (start?, end?);
        // walk back from the end to the shortest match that finishes there
        for i in (start..end).rev() {
            if at(i) == pat(p - 1) {
                p -= 1;
                if p == 0 {
                    start = i;
                    break;
                }
            }
        }
        if !forward {
            (start, end) = (len - end, len - start);
        }
        Some(Match { start, end, score: self.score(t, n, start, end) })
    }

    fn fuzzy_v2<S: Sym>(&self, forward: bool, t: &[S], n: Needle, trace: bool, sc: &mut Scratch, mut places: Option<&mut Vec<usize>>) -> Option<Match> {
        let m = n.chars.len();
        if m == 0 {
            return Some(Match { start: 0, end: 0, score: 0 });
        }
        if m > t.len() {
            return None;
        }
        if t.len().saturating_mul(m) > SLAB || m > 1000 {
            return self.fuzzy_v1(forward, t, n);
        }
        let (min, max) = window(t, n)?;
        let len = max - min;
        let Scratch { h0, c0, bonus, first, text, h, c } = sc;
        // the loop below writes every place of these four, so what an earlier line left in them does not matter
        if h0.len() < len {
            h0.resize(len, 0);
            c0.resize(len, 0);
            bonus.resize(len, 0);
            text.resize(len, '\0');
        }
        let (h0, c0, bonus, text) = (&mut h0[..len], &mut c0[..len], &mut bonus[..len], &mut text[..len]);
        first.clear();
        first.resize(m, 0);

        let better = |score: i32, max: i32| if forward { score > max } else { score >= max };
        let (mut best, mut best_at, mut p, mut last) = (0, 0, 0, 0);
        let (first_char, mut next_char) = (n.chars[0], n.chars[0]);
        let (mut prev_h, mut prev_class, mut in_gap) = (0, self.initial_class, false);
        // zipped, so that no place is checked against the length one by one
        let places_of_line = text.iter_mut().zip(bonus.iter_mut()).zip(h0.iter_mut().zip(c0.iter_mut()));
        for (off, (&sym, ((text, bonus), (h0, c0)))) in t[min..max].iter().zip(places_of_line).enumerate() {
            let cls = self.class(sym.ch());
            let ch = fold(sym.ch(), n);
            *text = ch;
            let b = self.matrix[prev_class & 7][cls & 7] as i32;
            *bonus = b as i16;
            prev_class = cls;
            if ch == next_char {
                if p < m {
                    first[p] = off;
                    p += 1;
                    next_char = n.chars[p.min(m - 1)];
                }
                last = off;
            }
            if ch == first_char {
                let score = SCORE_MATCH + b * BONUS_FIRST_MULT;
                *h0 = score as i16;
                *c0 = 1;
                if m == 1 && better(score, best) {
                    best = score;
                    best_at = off;
                    if forward && b >= BONUS_BOUNDARY {
                        break;
                    }
                }
                in_gap = false;
            } else {
                *h0 = (prev_h + if in_gap { GAP_EXT } else { GAP_START }).max(0) as i16;
                *c0 = 0;
                in_gap = true;
            }
            prev_h = *h0 as i32;
        }
        if p != m {
            return None;
        }
        if m == 1 {
            return Some(Match { start: min + best_at, end: min + best_at + 1, score: best });
        }

        let f0 = first[0];
        let width = last - f0 + 1;
        h.clear();
        h.resize(width * m, 0);
        c.clear();
        c.resize(width * m, 0);
        h[..width].copy_from_slice(&h0[f0..f0 + width]);
        c[..width].copy_from_slice(&c0[f0..f0 + width]);

        for pi in 1..m {
            let f = first[pi];
            let pc = n.chars[pi];
            let at = f - f0;
            // this row and the one above it; the one above is read from one column to the left (the diagonal)
            let (done, h_row) = h.split_at_mut(pi * width);
            let h_above = &done[(pi - 1) * width + at - 1..];
            let (done, c_row) = c.split_at_mut(pi * width);
            let c_above = &done[(pi - 1) * width + at - 1..];
            h_row[at - 1] = 0;
            let (mut left, mut gap) = (0, false);
            let cells = h_row[at..width].iter_mut().zip(&mut c_row[at..width]).zip(h_above.iter().zip(c_above));
            let line = text[f..=last].iter().zip(&bonus[f..=last]);
            for (k, ((&ch, &here), ((h_out, c_out), (&diag, &run)))) in line.zip(cells).enumerate() {
                let col = f + k;
                let mut s1 = 0;
                let s2 = left + if gap { GAP_EXT } else { GAP_START };
                let mut consecutive = 0usize;
                if pc == ch {
                    s1 = diag as i32 + SCORE_MATCH;
                    let mut b = here as i32;
                    consecutive = run as usize + 1;
                    if consecutive > 1 {
                        let fb = bonus[col + 1 - consecutive] as i32;
                        if b >= BONUS_BOUNDARY && b > fb {
                            consecutive = 1;
                        } else {
                            b = b.max(BONUS_CONSECUTIVE).max(fb);
                        }
                    }
                    if s1 + b < s2 {
                        s1 += here as i32;
                        consecutive = 0;
                    } else {
                        s1 += b;
                    }
                }
                *c_out = consecutive as i16;
                gap = s1 < s2;
                let score = s1.max(s2).max(0);
                if pi == m - 1 && better(score, best) {
                    best = score;
                    best_at = col;
                }
                *h_out = score as i16;
                left = score as i16 as i32;
            }
        }

        let mut j = f0;
        if trace {
            let mut i = m - 1;
            let mut prefer_match = true;
            j = best_at;
            loop {
                let base = i * width;
                let j0 = j - f0;
                let s = h[base + j0];
                let s1 = if i > 0 && j >= first[i] { h[base - width + j0 - 1] } else { 0 };
                let s2 = if j > first[i] { h[base + j0 - 1] } else { 0 };
                let row = i;
                if s > s1 && (s > s2 || (s == s2 && prefer_match)) {
                    if let Some(out) = places.as_deref_mut() {
                        out.push(min + j);
                    }
                    if i == 0 {
                        break;
                    }
                    i -= 1;
                }
                prefer_match = c[base + j0] > 1 || (row + 1 < m && j < last && j + 1 >= first[row + 1] && c[base + width + j0 + 1] > 0);
                // the C version relies on the break above; never step out of the window
                if j == f0 {
                    break;
                }
                j -= 1;
            }
        }
        Some(Match { start: min + j, end: min + best_at + 1, score: best })
    }

    fn exact<S: Sym>(&self, forward: bool, boundary: bool, t: &[S], n: Needle) -> Option<Match> {
        let (m, len) = (n.chars.len() as isize, t.len() as isize);
        if m == 0 {
            return Some(Match { start: 0, end: 0, score: 0 });
        }
        if len < m {
            return None;
        }
        window(t, n)?;
        let (mut p, mut best_pos, mut bonus, mut boundary_bonus, mut best_bonus) = (0isize, None, 0, 0, -1);
        let mut index = 0isize;
        while index < len {
            let i = if forward { index } else { len - index - 1 } as usize;
            let pi = if forward { p } else { m - p - 1 } as usize;
            let mut ok = n.chars[pi] == fold(t[i].ch(), n);
            if ok {
                let (head, tail) = (pi == 0, pi == m as usize - 1);
                if head {
                    bonus = self.bonus_at(t, i);
                }
                if boundary {
                    if forward && head {
                        boundary_bonus = bonus;
                    } else if !forward && tail {
                        boundary_bonus = if i + 1 < t.len() { self.bonus_at(t, i + 1) } else { self.bonus_white };
                    }
                    ok = boundary_bonus >= BONUS_BOUNDARY;
                    if ok && head {
                        ok = i == 0 || self.class(t[i - 1].ch()) <= DELIM;
                    }
                    if ok && tail {
                        ok = i + 1 == t.len() || self.class(t[i + 1].ch()) <= DELIM;
                    }
                }
            }
            if ok {
                p += 1;
                if p == m {
                    if bonus > best_bonus {
                        best_pos = Some(index);
                        best_bonus = bonus;
                    }
                    if bonus >= BONUS_BOUNDARY {
                        break;
                    }
                    index -= p - 1;
                    p = 0;
                    bonus = 0;
                }
            } else {
                index -= p;
                p = 0;
                bonus = 0;
            }
            index += 1;
        }
        let best = best_pos?;
        let (start, end) = if forward { (best - m + 1, best + 1) } else { (len - (best + 1), len - (best - m + 1)) };
        let (start, end) = (start as usize, end as usize);
        let score = if boundary {
            let mut score = bonus;
            let mut deduct = bonus - BONUS_BOUNDARY + 1;
            if start > 0 && t[start - 1].ch() == '_' {
                score -= deduct + 1;
                deduct = 1;
            }
            if end < t.len() && t[end].ch() == '_' {
                score -= deduct;
            }
            score + SCORE_MATCH * m as i32 + self.bonus_white * (m as i32 + 1)
        } else {
            self.score(t, n, start, end)
        };
        Some(Match { start, end, score })
    }

    fn prefix<S: Sym>(&self, t: &[S], n: Needle) -> Option<Match> {
        let m = n.chars.len();
        if m == 0 {
            return Some(Match { start: 0, end: 0, score: 0 });
        }
        let start = if is_space(n.chars[0]) { 0 } else { leading_spaces(t) };
        if t.len() - start < m || !(0..m).all(|i| fold(t[start + i].ch(), n) == n.chars[i]) {
            return None;
        }
        Some(Match { start, end: start + m, score: self.score(t, n, start, start + m) })
    }

    fn suffix<S: Sym>(&self, t: &[S], n: Needle) -> Option<Match> {
        let m = n.chars.len();
        let mut end = t.len();
        if m == 0 || !is_space(n.chars[m - 1]) {
            end -= trailing_spaces(t);
        }
        if m == 0 {
            return Some(Match { start: end, end, score: 0 });
        }
        let start = end.checked_sub(m)?;
        if !(0..m).all(|i| fold(t[start + i].ch(), n) == n.chars[i]) {
            return None;
        }
        Some(Match { start, end, score: self.score(t, n, start, end) })
    }

    fn equal<S: Sym>(&self, t: &[S], n: Needle) -> Option<Match> {
        let m = n.chars.len();
        if m == 0 {
            return None;
        }
        let lead = if is_space(n.chars[0]) { 0 } else { leading_spaces(t) };
        let trail = if is_space(n.chars[m - 1]) { 0 } else { trailing_spaces(t) };
        if t.len().checked_sub(lead + trail) != Some(m) || !(0..m).all(|i| fold(t[lead + i].ch(), n) == n.chars[i]) {
            return None;
        }
        let score = (SCORE_MATCH + self.bonus_white) * m as i32 + (BONUS_FIRST_MULT - 1) * self.bonus_white;
        Some(Match { start: lead, end: lead + m, score })
    }
}
