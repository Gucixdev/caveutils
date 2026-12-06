//! The search of the interface, on a thread of its own. Results are kept chunk by chunk: new input only costs the new
//! chunks, a longer query only the lines that matched the shorter one, a shortened query nothing at all.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::items::Chunk;
use crate::opts::Opts;
use crate::pattern::{Pattern, Work};
use crate::term::Waker;

/// Fewer lines than this are not worth starting threads for.
const ALONE: usize = 20_000;
/// How many hits the results of shorter queries may hold together before the oldest are dropped.
const KEPT: usize = 8 << 20;

#[derive(Clone, Copy)]
struct Hit {
    key: u64,
    line: u32,
}

/// The lines of one chunk that matched.
enum Hits {
    All,
    Some(Vec<Hit>),
}

impl Hits {
    fn len(&self, chunk: &Chunk) -> usize {
        match self {
            Hits::All => chunk.len(),
            Hits::Some(v) => v.len(),
        }
    }
    fn held(&self) -> usize {
        match self {
            Hits::All => 0,
            Hits::Some(v) => v.len(),
        }
    }
}

/// The matches of one query in the input read so far, put in order only as far as it is looked at.
#[derive(Default)]
pub struct Matches {
    /// Which query this answers, by the number `Matcher::search` gave.
    pub id: u64,
    pub query: Vec<u8>,
    pub found: usize,
    /// How many lines were searched.
    pub total: usize,
    chunks: Vec<Arc<Chunk>>,
    hits: Vec<Arc<Hits>>,
    sorted: bool,
    tac: bool,
    /// Sorted results: the part of the order that is known, and the next candidate of every chunk.
    order: Vec<(u32, u32)>,
    heads: BinaryHeap<Reverse<(u64, usize, u32)>>,
    /// Unsorted results: the number of matches before each chunk.
    before: Vec<usize>,
    /// Raw mode: every line in the order of the input, and whether it matched.
    raw: Option<Raw>,
}

struct Raw {
    order: Vec<(u32, u32)>,
    hit: Vec<bool>,
}

impl Matches {
    fn new(id: u64, query: Vec<u8>, chunks: Vec<Arc<Chunk>>, hits: Vec<Arc<Hits>>, sorted: bool, tac: bool) -> Matches {
        let mut m = Matches { id, query, sorted, tac, ..Matches::default() };
        for (c, (chunk, hit)) in chunks.iter().zip(&hits).enumerate() {
            m.before.push(m.found);
            m.found += hit.len(chunk);
            m.total += chunk.len();
            if let (true, Hits::Some(v)) = (sorted, &**hit) {
                if let Some(first) = v.first() {
                    m.heads.push(Reverse((first.key, m.rank_of_chunk(c, chunks.len()), 0)));
                }
            }
        }
        m.chunks = chunks;
        m.hits = hits;
        m
    }

    /// How many chunks of the input were searched.
    pub fn chunks(&self) -> usize {
        self.chunks.len()
    }

    /// Of equal keys the earlier chunk goes first, with `--tac` the later one. The mapping is its own inverse.
    fn rank_of_chunk(&self, c: usize, count: usize) -> usize {
        if self.tac { count - 1 - c } else { c }
    }

    /// The chunk and the line in it of the match at a place in the order.
    fn locate(&mut self, at: usize) -> Option<(usize, usize)> {
        if let Some(raw) = &self.raw {
            let n = raw.order.len();
            let (c, line) = *raw.order.get(if self.tac { n.checked_sub(at + 1)? } else { at })?;
            return Some((c as usize, line as usize));
        }
        self.locate_match(at)
    }

    /// The chunk and the line in it of the match at a place in the order of the matches.
    fn locate_match(&mut self, at: usize) -> Option<(usize, usize)> {
        if at >= self.found {
            return None;
        }
        if self.sorted {
            while self.order.len() <= at {
                let Reverse((_, rank, n)) = self.heads.pop()?;
                let c = self.rank_of_chunk(rank, self.chunks.len());
                let Hits::Some(v) = &*self.hits[c] else { return None };
                self.order.push((c as u32, v[n as usize].line));
                if let Some(next) = v.get(n as usize + 1) {
                    self.heads.push(Reverse((next.key, rank, n + 1)));
                }
            }
            let (c, line) = self.order[at];
            return Some((c as usize, line as usize));
        }
        let at = if self.tac { self.found - 1 - at } else { at };
        // the last chunk that starts at or before the place; chunks without matches start where the next one does
        let c = self.before.partition_point(|&b| b <= at) - 1;
        let n = at - self.before[c];
        let line = match &*self.hits[c] {
            Hits::All => n,
            Hits::Some(v) => v[n].line as usize,
        };
        Some((c, line))
    }

    /// How many places the list has: the matches, or with raw mode every line.
    pub fn len(&self) -> usize {
        self.raw.as_ref().map_or(self.found, |r| r.order.len())
    }

    pub fn is_raw(&self) -> bool {
        self.raw.is_some()
    }

    /// Whether the line at a place matched; in raw mode the others are shown too.
    pub fn hit(&self, at: usize) -> bool {
        self.raw.as_ref().is_none_or(|r| r.hit[if self.tac { r.hit.len() - 1 - at } else { at }])
    }

    /// Lists every line, in the order of the input, the ones that did not match or were taken out with them.
    fn make_raw(&mut self) {
        let (mut order, mut hit) = (Vec::new(), Vec::new());
        for (c, chunk) in self.chunks.iter().enumerate() {
            let mut matched = vec![false; chunk.len()];
            match &*self.hits[c] {
                Hits::All => matched.fill(true),
                Hits::Some(v) => v.iter().for_each(|h| matched[h.line as usize] = true),
            }
            for (line, m) in matched.into_iter().enumerate() {
                // what was taken out stays in the list, as one that did not match
                order.push((c as u32, line as u32));
                hit.push(m);
            }
        }
        self.raw = Some(Raw { order, hit });
    }

    /// The match at a place among the matches only, which in raw mode is not a place of the list.
    pub fn matched(&mut self, at: usize) -> Option<(usize, &[u8])> {
        let (c, line) = self.locate_match(at)?;
        let chunk = &self.chunks[c];
        Some((chunk.first + line, chunk.line(line)))
    }

    /// The place in the list of the line with that number in the input.
    pub fn place_of(&mut self, id: usize) -> Option<usize> {
        (0..self.len()).find(|&at| self.get(at).is_some_and(|(i, _)| i == id))
    }

    /// The line at a place in the order and its number in the input.
    pub fn get(&mut self, at: usize) -> Option<(usize, &[u8])> {
        let (c, line) = self.locate(at)?;
        let chunk = &self.chunks[c];
        Some((chunk.first + line, chunk.line(line)))
    }
}

/// What a search depends on besides the query and the lines.
#[derive(Clone, Default)]
struct Rules {
    sort: bool,
    raw: bool,
    /// Which input the lines are of: it changes when the input is read anew.
    input: u64,
    /// The numbers of the lines that were taken out of the input.
    denied: Arc<HashSet<usize>>,
}

struct Request {
    id: u64,
    query: Vec<u8>,
    chunks: Vec<Arc<Chunk>>,
    rules: Rules,
}

struct Remembered {
    query: Vec<u8>,
    hits: Vec<Arc<Hits>>,
}

/// Whether every line that matches `new` also matched `old`.
fn narrows(opts: &Opts, old: &[u8], new: &[u8]) -> bool {
    // `'word'` asks for a whole word; with more typed after it, it is a piece of text again, which may stand anywhere
    let word = |t: &[u8]| t.len() > 2 && t.starts_with(b"'") && t.ends_with(b"'");
    !old.is_empty() && new.starts_with(old) && (!opts.extended || !new.iter().any(|b| b"!|$\\".contains(b)) && !old.split(|&b| b == b' ').any(word))
}

fn rank_chunk(pattern: &Pattern, opts: &Opts, chunk: &Chunk, among: Option<&Hits>, work: &mut Work) -> Hits {
    if pattern.is_empty() {
        return Hits::All;
    }
    let mut hits = Vec::new();
    let mut try_line = |line: usize| {
        if let Some(key) = pattern.rank(chunk.line(line), work) {
            hits.push(Hit { key, line: line as u32 });
        }
    };
    match among {
        Some(Hits::Some(v)) => {
            // the earlier results are in order of rank; lines are to be tried in the order they came
            let mut lines: Vec<u32> = v.iter().map(|h| h.line).collect();
            lines.sort_unstable();
            lines.iter().for_each(|&l| try_line(l as usize));
        }
        _ => (0..chunk.len()).for_each(&mut try_line),
    }
    if pattern.sorts() {
        if opts.tac {
            hits.reverse();
        }
        hits.sort_by_key(|h| h.key);
    }
    Hits::Some(hits)
}

/// The hits of a chunk without the lines that were taken out. What is remembered keeps them.
fn without(denied: &HashSet<usize>, chunk: &Chunk, hits: Arc<Hits>) -> Arc<Hits> {
    let out = |line: usize| denied.contains(&(chunk.first + line));
    let kept = match &*hits {
        Hits::All if (0..chunk.len()).any(out) => (0..chunk.len()).filter(|&l| !out(l)).map(|l| Hit { key: 0, line: l as u32 }).collect(),
        Hits::Some(v) if v.iter().any(|h| out(h.line as usize)) => v.iter().copied().filter(|h| !out(h.line as usize)).collect(),
        _ => return hits,
    };
    Arc::new(Hits::Some(kept))
}

/// None when another query was asked for in the meantime.
fn answer(opts: &Opts, memory: &mut Vec<Remembered>, request: Request, latest: &AtomicU64) -> Option<Matches> {
    let Request { id, query, chunks, rules } = request;
    let pattern = Pattern::new(opts, &query);
    // only the results of queries that lead up to this one are of further use
    memory.retain(|r| r.query == query || narrows(opts, &r.query, &query));
    // where words may have mistakes a longer query is not a narrower one: only its own results are of use
    let base = memory.last().filter(|r| r.query == query || !pattern.forgives());
    let same = base.is_some_and(|r| r.query == query);

    let mut hits: Vec<Option<Arc<Hits>>> = (0..chunks.len()).map(|c| base.filter(|_| same).and_then(|r| r.hits.get(c).cloned())).collect();
    let todo: Vec<usize> = (0..chunks.len()).filter(|&c| hits[c].is_none()).collect();
    let among = |c: usize| base.filter(|_| !same).and_then(|r| r.hits.get(c)).map(|h| &**h);
    let canceled = || latest.load(Ordering::Relaxed) != id;
    let cost: usize = if pattern.is_empty() { 0 } else { todo.iter().map(|&c| among(c).map_or(chunks[c].len(), |h| h.held())).sum() };

    let threads = if cost < ALONE { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(todo.len()) };
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(todo.len()));
    let run = || {
        let mut work = Work::default();
        let mut mine = Vec::new();
        while let Some(&c) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
            if canceled() {
                break;
            }
            mine.push((c, Arc::new(rank_chunk(&pattern, opts, &chunks[c], among(c), &mut work))));
        }
        done.lock().expect("a search thread failed").append(&mut mine);
    };
    if threads <= 1 {
        run();
    } else {
        std::thread::scope(|s| {
            for _ in 1..threads {
                s.spawn(&run);
            }
            run();
        });
    }
    if canceled() {
        return None;
    }
    for (c, h) in done.into_inner().expect("a search thread failed") {
        hits[c] = Some(h);
    }
    let hits: Vec<Arc<Hits>> = hits.into_iter().flatten().collect();
    let sorted = pattern.sorts();

    if same {
        memory.pop();
    }
    memory.push(Remembered { query: query.clone(), hits: hits.clone() });
    let mut held: usize = memory.iter().flat_map(|r| &r.hits).map(|h| h.held()).sum();
    while held > KEPT && memory.len() > 1 {
        held -= memory.remove(0).hits.iter().map(|h| h.held()).sum::<usize>();
    }
    let hits = if rules.denied.is_empty() { hits } else { hits.into_iter().zip(&chunks).map(|(h, c)| without(&rules.denied, c, h)).collect() };
    let mut matches = Matches::new(id, query, chunks, hits, sorted, opts.tac);
    if rules.raw {
        matches.make_raw();
    }
    Some(matches)
}

pub struct Matcher {
    to: Sender<Request>,
    pub results: Receiver<Matches>,
    latest: Arc<AtomicU64>,
    query: Vec<u8>,
    id: u64,
    rules: Rules,
    /// The rules changed since the last search: the same query asks for another answer.
    changed: bool,
}

impl Matcher {
    pub fn start(opts: Arc<Opts>, waker: Waker) -> Matcher {
        let (to, requests) = mpsc::channel::<Request>();
        let (answers, results) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let current = latest.clone();
        let rules = Rules { sort: opts.sort, raw: opts.raw, ..Rules::default() };
        std::thread::spawn(move || {
            let mut memory = Vec::new();
            let mut own = Opts::clone(&opts);
            let mut input = 0;
            while let Ok(mut request) = requests.recv() {
                while let Ok(newer) = requests.try_recv() {
                    request = newer;
                }
                // what was remembered was ranked otherwise, or is of other lines
                if own.sort != request.rules.sort || input != request.rules.input {
                    (own.sort, input) = (request.rules.sort, request.rules.input);
                    memory.clear();
                }
                if let Some(matches) = answer(&own, &mut memory, request, &current) {
                    if answers.send(matches).is_err() {
                        return;
                    }
                    waker.wake();
                }
            }
        });
        Matcher { to, results, latest, query: Vec::new(), id: 0, rules, changed: false }
    }

    pub fn sorts(&self) -> bool {
        self.rules.sort
    }

    pub fn raw(&self) -> bool {
        self.rules.raw
    }

    pub fn set_raw(&mut self, on: bool) {
        if self.rules.raw != on {
            self.rules.raw = on;
            self.changed = true;
        }
    }

    pub fn toggle_sort(&mut self) {
        self.rules.sort = !self.rules.sort;
        self.changed = true;
    }

    /// Takes lines, by their numbers, out of what searches find from now on.
    pub fn deny(&mut self, lines: &[usize]) {
        Arc::make_mut(&mut self.rules.denied).extend(lines);
        self.changed = true;
    }

    /// The lines of the coming searches are of an input read anew.
    pub fn new_input(&mut self) {
        self.rules.input += 1;
        self.rules.denied = Arc::default();
        self.changed = true;
    }

    /// Asks for the matches of a query. A search for another query is given up; one for the same query over less input
    /// is allowed to finish. Returns the number the answer will carry.
    pub fn search(&mut self, query: &[u8], chunks: &[Arc<Chunk>]) -> u64 {
        if self.id == 0 || self.changed || query != self.query {
            self.changed = false;
            self.id += 1;
            self.query = query.to_vec();
            self.latest.store(self.id, Ordering::Relaxed);
        }
        // the thread lives as long as the sending end does
        let _ = self.to.send(Request { id: self.id, query: query.to_vec(), chunks: chunks.to_vec(), rules: self.rules.clone() });
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algo::{lower, normalize_char};
    use crate::items;
    use crate::opts::{self, Parsed};
    use std::collections::HashMap;

    fn options(args: &[&str]) -> Opts {
        match opts::parse(None, args.iter().map(Into::into)) {
            Ok(Parsed::Run(o)) => *o,
            _ => panic!("bad options"),
        }
    }

    fn chunks(parts: &[&str]) -> Vec<Arc<Chunk>> {
        let mut first = 0;
        parts
            .iter()
            .map(|p| {
                let c = items::chunk(p.as_bytes(), first);
                first += c.len();
                Arc::new(c)
            })
            .collect()
    }

    fn listed(m: &mut Matches) -> Vec<String> {
        (0..m.found).map(|i| String::from_utf8_lossy(m.get(i).expect("a match").1).into_owned()).collect()
    }

    fn ask(opts: &Opts, memory: &mut Vec<Remembered>, id: u64, query: &str, input: &[Arc<Chunk>]) -> Vec<String> {
        let rules = Rules { sort: opts.sort, ..Rules::default() };
        let request = Request { id, query: query.as_bytes().to_vec(), chunks: input.to_vec(), rules };
        listed(&mut answer(opts, memory, request, &AtomicU64::new(id)).expect("not canceled"))
    }

    #[test]
    fn order_across_chunks() {
        let input = chunks(&["xxab\nzz\nab", "ab\nxab", "none"]);
        for (args, query, want) in [
            (&[][..], "ab", &["ab", "ab", "xab", "xxab"][..]),
            (&["--tac"], "ab", &["ab", "ab", "xab", "xxab"]),
            (&["--no-sort"], "ab", &["xxab", "ab", "ab", "xab"]),
            (&["--tac", "--no-sort"], "", &["none", "xab", "ab", "ab", "zz", "xxab"]),
            (&[], "", &["xxab", "zz", "ab", "ab", "xab", "none"]),
        ] {
            assert_eq!(ask(&options(args), &mut Vec::new(), 1, query, &input), want, "{args:?} {query:?}");
        }
    }

    #[test]
    fn denied_lines_are_left_out_and_still_remembered() {
        let input = chunks(&["xxab\nzz\nab", "ab\nxab\nnone"]);
        let denied = Rules { sort: true, denied: Arc::new([2, 5].into()), ..Rules::default() };
        let mut memory = Vec::new();
        for (query, want) in [("ab", &["ab", "xab", "xxab"][..]), ("", &["xxab", "zz", "ab", "xab"])] {
            let request = Request { id: 1, query: query.as_bytes().to_vec(), chunks: input.clone(), rules: denied.clone() };
            assert_eq!(listed(&mut answer(&options(&[]), &mut memory, request, &AtomicU64::new(1)).expect("not canceled")), want);
        }
        assert_eq!(ask(&options(&[]), &mut memory, 1, "ab", &input), ["ab", "ab", "xab", "xxab"]);
    }

    #[test]
    fn remembered_results_give_the_same_answers() {
        let opts = options(&[]);
        let input = chunks(&["alpha\nbeta\ngamma", "delta\nepsilon\nbarbet"]);
        let mut memory = Vec::new();
        for (id, query) in ["b", "be", "bet", "be", "b", "ba", "", "a", "a !l"].iter().enumerate() {
            // first over one chunk, then over both, as when input is still arriving
            for upto in [1, 2] {
                let got = ask(&opts, &mut memory, id as u64 + 1, query, &input[..upto]);
                assert_eq!(got, ask(&opts, &mut Vec::new(), 1, query, &input[..upto]), "{query:?} {upto}");
            }
        }
    }

    #[test]
    fn longer_queries_that_match_other_lines_are_searched_anew() {
        let input = chunks(&["xfoo'x\n a foo b\nfoo'y z\nzzz"]);
        for args in [&[][..], &["--exact"]] {
            let opts = options(args);
            let mut memory = Vec::new();
            for query in ["'foo'", "'foo'x", "'foo'", "'foo' z", "'foo'y", "z 'foo'", "z 'foo'y"] {
                assert_eq!(ask(&opts, &mut memory, 1, query, &input), ask(&opts, &mut Vec::new(), 1, query, &input), "{args:?} {query:?}");
            }
        }
    }

    /// Every word of up to `longest` of the letters.
    fn words(letters: &[u8], longest: usize) -> Vec<Vec<u8>> {
        let mut all = vec![Vec::new()];
        let mut from = 0;
        for _ in 0..longest {
            let to = all.len();
            for i in from..to {
                for &letter in letters {
                    let mut word: Vec<u8> = all[i].clone();
                    word.push(letter);
                    all.push(word);
                }
            }
            from = to;
        }
        all
    }

    #[test]
    fn where_results_are_reused_no_other_line_can_match() {
        let lines = words(b"aAb' ^", 4);
        for args in [&[][..], &["--exact"], &["--no-extended"]] {
            let opts = options(args);
            let queries = words(b"aAb' ^\\", 5);
            let found: HashMap<&[u8], Vec<bool>> = queries
                .iter()
                .map(|q| {
                    let pattern = Pattern::new(&opts, q);
                    let mut work = Work::default();
                    (&q[..], lines.iter().map(|l| pattern.is_empty() || pattern.rank(l, &mut work).is_some()).collect())
                })
                .collect();
            for new in &queries {
                for cut in 0..new.len() {
                    let old = &new[..cut];
                    if narrows(&opts, old, new) {
                        let lost = found[&new[..]].iter().zip(&found[old]).position(|(&now, &before)| now && !before);
                        assert_eq!(lost.map(|i| String::from_utf8_lossy(&lines[i])), None, "{args:?} {} then {}", old.escape_ascii(), new.escape_ascii());
                    }
                }
            }
        }
    }

    /// What lean4/Fzf/Narrow.lean takes for granted about the tables, on every character there is.
    #[test]
    fn the_tables_are_as_the_proof_takes_them() {
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            assert!(lower(c) != '\'' || c == '\'', "{c:?} lowers to a quote");
            let plain = normalize_char(c);
            assert!(lower(plain) != plain || normalize_char(lower(c)) == plain, "{c:?} gives {plain:?}");
        }
    }

    #[test]
    fn with_typos_the_better_reading_of_a_word_counts() {
        let input = chunks(&["src/launcher.rs\nsrc/menu.rs\nxlxaxuxcxnxhxexrx", "docs/launcher.md\nzzz"]);
        for (args, query, want) in [
            (&[][..], "laucnher", &["xlxaxuxcxnxhxexrx"][..]),
            // the word in one piece with one mistake goes above its characters strewn over a line
            (&["--typos"], "laucnher", &["src/launcher.rs", "docs/launcher.md", "xlxaxuxcxnxhxexrx"]),
            (&["--typos"], "laucnher docs", &["docs/launcher.md"]),
            (&["--typos"], "laucnher !docs", &["src/launcher.rs", "xlxaxuxcxnxhxexrx"]),
            // the signs mean what they say
            (&["--typos"], "'laucnher", &[]),
            (&["--typos"], "^laucnh", &[]),
            // a short word with a mistake would be found anywhere
            (&["--typos"], "mneu", &[]),
            (&["--typos", "--exact"], "menux", &["src/menu.rs"]),
            (&["--typos", "--no-extended"], "src/mneu", &["src/menu.rs"]),
            (&["--typos", "--no-sort"], "laucnher", &["src/launcher.rs", "xlxaxuxcxnxhxexrx", "docs/launcher.md"]),
        ] {
            assert_eq!(ask(&options(args), &mut Vec::new(), 1, query, &input), want, "{args:?} {query}");
        }
    }

    /// A word that is long enough to have mistakes only now is not looked for among the results of its beginning.
    #[test]
    fn with_typos_a_longer_query_is_searched_anew() {
        let input = chunks(&["a manus b\nthe menu", "mnus\nzz"]);
        for args in [&["--typos"][..], &["--typos", "--exact"]] {
            let opts = options(args);
            let mut memory = Vec::new();
            for (n, query) in ["menu", "menus", "menuss", "menus", "menu", "menus zz"].into_iter().enumerate() {
                let id = n as u64 + 1;
                assert_eq!(ask(&opts, &mut memory, id, query, &input), ask(&opts, &mut Vec::new(), id, query, &input), "{args:?} {query}");
            }
        }
        let opts = options(&["--typos", "--exact"]);
        let mut memory = Vec::new();
        assert_eq!(ask(&opts, &mut memory, 1, "menu", &input), ["the menu"]);
        assert_eq!(ask(&opts, &mut memory, 2, "menus", &input), ["mnus", "the menu", "a manus b"]);
    }
}
