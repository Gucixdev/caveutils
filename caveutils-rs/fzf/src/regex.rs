//! A small regular expression engine for `--delimiter`: the syntax of Go's `regexp` that delimiters use (alternation,
//! groups, classes, `\d \w \s \b`, `* + ? {n,m}` with their lazy forms, `^ $`, `(?i)`), matching the leftmost
//! alternative first as Go does. A pattern outside it does not compile, and the caller then takes it as plain text.

use crate::algo::Sym;

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Vec<(char, char)>, bool),
    Begin,
    End,
    Boundary(bool),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, usize, usize, bool),
}

#[derive(Clone, Debug)]
pub struct Regex {
    root: Node,
    fold: bool,
}

const MAX_REPEAT: usize = 1000;

struct Parser<'a> {
    text: &'a [char],
    at: usize,
    fold: bool,
}

type Ranges = Vec<(char, char)>;

fn digits() -> Ranges {
    vec![('0', '9')]
}

fn words() -> Ranges {
    vec![('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')]
}

fn spaces() -> Ranges {
    vec![('\t', '\n'), ('\x0c', '\r'), (' ', ' ')]
}

/// The characters not in `ranges`, which must be sorted and not overlap.
fn complement(mut ranges: Ranges) -> Ranges {
    ranges.sort_unstable();
    let (mut out, mut next) = (Vec::new(), 0u32);
    for (a, b) in ranges {
        if (a as u32) > next {
            out.push((char::from_u32(next).unwrap_or('\0'), char::from_u32(a as u32 - 1).unwrap_or('\0')));
        }
        next = next.max(b as u32 + 1);
    }
    // the surrogates are skipped by the char type
    if next <= char::MAX as u32 {
        out.push((char::from_u32(next).unwrap_or('\u{e000}'), char::MAX));
    }
    out
}

fn posix(name: &str) -> Option<Ranges> {
    Some(match name {
        "alnum" => vec![('0', '9'), ('A', 'Z'), ('a', 'z')],
        "alpha" => vec![('A', 'Z'), ('a', 'z')],
        "ascii" => vec![('\0', '\x7f')],
        "blank" => vec![('\t', '\t'), (' ', ' ')],
        "cntrl" => vec![('\0', '\x1f'), ('\x7f', '\x7f')],
        "digit" => digits(),
        "graph" => vec![('!', '~')],
        "lower" => vec![('a', 'z')],
        "print" => vec![(' ', '~')],
        "punct" => vec![('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "space" => vec![('\t', '\r'), (' ', ' ')],
        "upper" => vec![('A', 'Z')],
        "word" => words(),
        "xdigit" => vec![('0', '9'), ('A', 'F'), ('a', 'f')],
        _ => return None,
    })
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let yes = self.peek() == Some(c);
        self.at += usize::from(yes);
        yes
    }

    fn alternation(&mut self) -> Option<Node> {
        let mut options = vec![self.concatenation()?];
        while self.eat('|') {
            options.push(self.concatenation()?);
        }
        Some(if options.len() == 1 { options.remove(0) } else { Node::Alt(options) })
    }

    fn concatenation(&mut self) -> Option<Node> {
        let mut parts = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            parts.push(self.quantified(atom)?);
        }
        Some(match parts.len() {
            0 => Node::Empty,
            1 => parts.remove(0),
            _ => Node::Cat(parts),
        })
    }

    /// `{n}`, `{n,}` or `{n,m}` at the cursor, which is otherwise a plain brace.
    fn braces(&mut self) -> Option<Option<(usize, usize)>> {
        let start = self.at;
        let number = |p: &mut Parser| {
            let from = p.at;
            while p.peek().is_some_and(|c| c.is_ascii_digit()) {
                p.at += 1;
            }
            (p.at > from).then(|| p.text[from..p.at].iter().collect::<String>().parse::<usize>().unwrap_or(usize::MAX))
        };
        self.at += 1;
        let min = number(self);
        let range = match min {
            None => None,
            Some(min) if self.eat('}') => Some((min, min)),
            Some(min) if self.eat(',') => {
                if self.eat('}') {
                    Some((min, usize::MAX))
                } else {
                    number(self).filter(|_| self.eat('}')).map(|max| (min, max))
                }
            }
            Some(_) => None,
        };
        match range {
            Some((min, max)) if min > MAX_REPEAT || (max != usize::MAX && (max > MAX_REPEAT || max < min)) => None,
            Some(r) => Some(Some(r)),
            None => {
                self.at = start;
                Some(None)
            }
        }
    }

    fn quantified(&mut self, atom: Node) -> Option<Node> {
        let (min, max) = match self.peek() {
            Some('*') => (0, usize::MAX),
            Some('+') => (1, usize::MAX),
            Some('?') => (0, 1),
            Some('{') => match self.braces()? {
                Some(r) => {
                    let lazy = self.eat('?');
                    return self.nested(Node::Repeat(Box::new(atom), r.0, r.1, !lazy));
                }
                None => return Some(atom),
            },
            _ => return Some(atom),
        };
        self.at += 1;
        let lazy = self.eat('?');
        self.nested(Node::Repeat(Box::new(atom), min, max, !lazy))
    }

    /// A repetition of a repetition is an error in Go.
    fn nested(&mut self, node: Node) -> Option<Node> {
        match self.peek() {
            Some('*' | '+' | '?') => None,
            Some('{') if self.braces()?.is_some() => None,
            _ => Some(node),
        }
    }

    fn atom(&mut self) -> Option<Node> {
        let c = self.peek()?;
        self.at += 1;
        Some(match c {
            '(' => {
                if self.eat('?') {
                    if self.eat(':') {
                        let inner = self.alternation()?;
                        return self.eat(')').then_some(inner);
                    }
                    // flags: only `i`, for the rest of the pattern
                    let mut set = false;
                    while let Some(f) = self.peek() {
                        self.at += 1;
                        match f {
                            'i' => set = true,
                            ')' => {
                                self.fold |= set;
                                return Some(Node::Empty);
                            }
                            _ => return None,
                        }
                    }
                    return None;
                }
                let inner = self.alternation()?;
                return self.eat(')').then_some(inner);
            }
            ')' => return None,
            '*' | '+' | '?' => return None,
            '.' => Node::Any,
            '^' => Node::Begin,
            '$' => Node::End,
            '[' => self.class()?,
            '\\' => self.escape()?,
            c => Node::Char(c),
        })
    }

    fn escape(&mut self) -> Option<Node> {
        let c = self.peek()?;
        self.at += 1;
        Some(match c {
            'd' => Node::Class(digits(), false),
            'D' => Node::Class(digits(), true),
            'w' => Node::Class(words(), false),
            'W' => Node::Class(words(), true),
            's' => Node::Class(spaces(), false),
            'S' => Node::Class(spaces(), true),
            'b' => Node::Boundary(true),
            'B' => Node::Boundary(false),
            'A' => Node::Begin,
            'z' => Node::End,
            _ => Node::Char(self.literal(c)?),
        })
    }

    /// What an escaped character stands for: a control character, or the punctuation itself.
    fn literal(&self, c: char) -> Option<char> {
        Some(match c {
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            'f' => '\x0c',
            'v' => '\x0b',
            'a' => '\x07',
            // an escaped character that is not a letter or a digit stands for itself
            c if c.is_ascii() && !c.is_ascii_alphanumeric() => c,
            _ => return None,
        })
    }

    fn class(&mut self) -> Option<Node> {
        let negated = self.eat('^');
        let mut ranges: Ranges = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek()?;
            self.at += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            let low = match c {
                '[' if self.peek() == Some(':') => {
                    let rest: String = self.text[self.at + 1..].iter().collect();
                    let end = rest.find(":]")?;
                    let (name, no) = rest[..end].strip_prefix('^').map_or((&rest[..end], false), |n| (n, true));
                    let set = posix(name)?;
                    ranges.extend(if no { complement(set) } else { set });
                    self.at += 1 + rest[..end].chars().count() + 2;
                    continue;
                }
                '\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    match e {
                        'd' => ranges.extend(digits()),
                        'w' => ranges.extend(words()),
                        's' => ranges.extend(spaces()),
                        'D' => ranges.extend(complement(digits())),
                        'W' => ranges.extend(complement(words())),
                        'S' => ranges.extend(complement(spaces())),
                        _ => {
                            let low = self.literal(e)?;
                            self.range_to(low, &mut ranges)?;
                        }
                    }
                    continue;
                }
                c => c,
            };
            self.range_to(low, &mut ranges)?;
        }
        Some(Node::Class(ranges, negated))
    }

    /// Adds `low`, or `low-high` when a dash and a character follow.
    fn range_to(&mut self, low: char, ranges: &mut Ranges) -> Option<()> {
        if self.peek() == Some('-') && self.text.get(self.at + 1).is_some_and(|&c| c != ']') {
            self.at += 1;
            let mut high = self.peek()?;
            self.at += 1;
            if high == '\\' {
                let e = self.peek()?;
                self.at += 1;
                high = self.literal(e)?;
            }
            if high < low {
                return None;
            }
            ranges.push((low, high));
        } else {
            ranges.push((low, low));
        }
        Some(())
    }
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Regex {
    /// Compiles a pattern; `None` when it is not valid in the syntax above.
    pub fn new(pattern: &str) -> Option<Regex> {
        let text: Vec<char> = pattern.chars().collect();
        let mut parser = Parser { text: &text, at: 0, fold: false };
        let root = parser.alternation()?;
        (parser.at == text.len()).then_some(Regex { root, fold: parser.fold })
    }

    /// Where the leftmost match at or after `from` begins and ends.
    pub fn find_from<S: Sym>(&self, text: &[S], from: usize) -> Option<(usize, usize)> {
        let t = Text { chars: text, fold: self.fold };
        (from..=text.len()).find_map(|start| {
            let mut end = None;
            t.walk(&self.root, start, &mut |p| {
                end = Some(p);
                true
            })
            .then(|| (start, end.unwrap_or(start)))
        })
    }

    /// All the matches that do not overlap, as Go's `FindAllStringIndex` returns them: an empty match right after
    /// another one is left out.
    pub fn find_all<S: Sym>(&self, text: &[S]) -> Vec<(usize, usize)> {
        let (mut out, mut pos, mut previous) = (Vec::new(), 0, usize::MAX);
        while pos <= text.len() {
            let Some((start, end)) = self.find_from(text, pos) else { break };
            let mut accept = true;
            if end == pos {
                // an empty match: not taken right after another match, and the search goes on one character
                accept = start != previous;
                pos += 1;
            } else {
                pos = end;
            }
            previous = end;
            if accept {
                out.push((start, end));
            }
        }
        out
    }
}

struct Text<'t, S> {
    chars: &'t [S],
    fold: bool,
}

impl<S: Sym> Text<'_, S> {
    fn at(&self, i: usize) -> Option<char> {
        self.chars.get(i).map(|c| c.ch())
    }

    fn is_word_at(&self, i: usize) -> bool {
        self.at(i).is_some_and(word)
    }

    /// Matches `node` at `pos` and calls `next` with each place it can end at, until that says yes.
    fn walk(&self, node: &Node, pos: usize, next: &mut dyn FnMut(usize) -> bool) -> bool {
        match node {
            Node::Empty => next(pos),
            Node::Char(c) => match self.at(pos) {
                Some(t) if t == *c || (self.fold && lower(t) == lower(*c)) => next(pos + 1),
                _ => false,
            },
            Node::Any => self.at(pos).is_some_and(|c| c != '\n') && next(pos + 1),
            Node::Class(ranges, negated) => match self.at(pos) {
                Some(c) => {
                    let inside = |c: char| ranges.iter().any(|&(a, b)| a <= c && c <= b);
                    let hit = inside(c) || (self.fold && (inside(lower(c)) || c.to_uppercase().next().is_some_and(inside)));
                    hit != *negated && next(pos + 1)
                }
                None => false,
            },
            Node::Begin => pos == 0 && next(pos),
            Node::End => pos == self.chars.len() && next(pos),
            Node::Boundary(want) => {
                let before = pos > 0 && self.is_word_at(pos - 1);
                (before != self.is_word_at(pos)) == *want && next(pos)
            }
            Node::Cat(parts) => self.sequence(parts, pos, next),
            Node::Alt(options) => options.iter().any(|o| self.walk(o, pos, next)),
            Node::Repeat(inner, min, max, greedy) => self.repeat(inner, *min, *max, *greedy, 0, pos, next),
        }
    }

    fn sequence(&self, parts: &[Node], pos: usize, next: &mut dyn FnMut(usize) -> bool) -> bool {
        match parts.split_first() {
            None => next(pos),
            Some((first, rest)) => self.walk(first, pos, &mut |p| self.sequence(rest, p, next)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(&self, inner: &Node, min: usize, max: usize, greedy: bool, count: usize, pos: usize, next: &mut dyn FnMut(usize) -> bool) -> bool {
        let more = |this: &Self, next: &mut dyn FnMut(usize) -> bool| {
            count < max
                && this.walk(inner, pos, &mut |p| {
                    // a round that moves nowhere once the minimum is met would go on for ever
                    (p != pos || count < min) && this.repeat(inner, min, max, greedy, count + 1, p, next)
                })
        };
        // the order of the two is the point: a greedy repeat tries one more round first
        #[allow(clippy::if_same_then_else)]
        if greedy {
            more(self, next) || (count >= min && next(pos))
        } else {
            (count >= min && next(pos)) || more(self, next)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(pattern: &str, text: &str) -> Vec<(usize, usize)> {
        let chars: Vec<char> = text.chars().collect();
        #[derive(Clone, Copy)]
        struct C(char);
        impl Sym for C {
            fn ch(self) -> char {
                self.0
            }
            fn find(_: &[Self], _: crate::algo::Needle, _: char) -> Option<usize> {
                None
            }
            fn count(bytes: &[u8]) -> usize {
                bytes.len()
            }
        }
        let wrapped: Vec<C> = chars.into_iter().map(C).collect();
        Regex::new(pattern).expect("compiles").find_all(&wrapped)
    }

    #[test]
    fn matches_like_go() {
        assert_eq!(all("[:/]", "a:b/c"), [(1, 2), (3, 4)]);
        assert_eq!(all("[:/]+", "a:/b"), [(1, 3)]);
        assert_eq!(all("a|ab", "ab"), [(0, 1)]);
        assert_eq!(all("a*", "baaac"), [(0, 0), (1, 4), (5, 5)]);
        assert_eq!(all("a+?", "aaa"), [(0, 1), (1, 2), (2, 3)]);
        assert_eq!(all(r"\d{2,3}", "1 22 4444"), [(2, 4), (5, 8)]);
        assert_eq!(all(r"\s+|,", "a , b"), [(1, 2), (2, 3), (3, 4)]);
        assert_eq!(all("(?i)ab", "xAB"), [(1, 3)]);
        assert_eq!(all(r"\bfoo\b", "a foo b"), [(2, 5)]);
        assert_eq!(all("[^a-c]", "abd"), [(2, 3)]);
        assert_eq!(all("[[:digit:]]+", "a12"), [(1, 3)]);
    }

    #[test]
    fn what_does_not_compile() {
        for bad in ["*a", "a**", "(a", "a)", "[a", "[b-a]", r"\q", "a{2,1}", "(?x)a"] {
            assert!(Regex::new(bad).is_none(), "{bad}");
        }
        assert!(Regex::new("a{").is_some());
    }
}
