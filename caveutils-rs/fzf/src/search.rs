//! The filter: reads the input in blocks and has them split into lines and ranked while the reading goes on. There is
//! no list of items; a result is a place in its block.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::io::{self, ErrorKind, Read, Write};
use std::sync::{Mutex, mpsc};

use crate::ansi;
use crate::opts::{Opts, Part};
use crate::pattern::{Pattern, Work};
use crate::scan::find2;

const BLOCK: usize = 256 * 1024;

struct Hit {
    key: u64,
    start: u32,
    len: u32,
}

/// Whole lines of the input and the ones among them that matched.
pub struct Block {
    data: Vec<u8>,
    hits: Vec<Hit>,
    /// The number of its first line; counted only when `--accept-nth` prints numbers.
    first: usize,
}

fn rank_block(opts: &Opts, pattern: &Pattern, first: usize, data: Vec<u8>, work: &mut Work) -> Block {
    let separator = if opts.read0 { 0 } else { b'\n' };
    let mut hits = Vec::new();
    let mut start = 0;
    while start < data.len() {
        let end = find2(&data[start..], separator, separator).map_or(data.len(), |i| start + i);
        if let Some(key) = pattern.rank(&data[start..end], work) {
            hits.push(Hit { key, start: start as u32, len: (end - start) as u32 });
        }
        start = end + 1;
    }
    if opts.tac {
        hits.reverse();
    }
    if pattern.sorts() {
        // stable: lines of equal rank stay in the order they came (or its reverse with --tac)
        hits.sort_by_key(|h| h.key);
    }
    Block { data, hits, first }
}

/// Cuts the input into blocks that end after a separator and hands them out. A block is longer than `BLOCK` only when a
/// line is. With `eager` the whole lines of every single read are handed out at once, without waiting for more.
fn read_blocks(mut input: impl Read, separator: u8, eager: bool, mut send: impl FnMut(Vec<u8>)) -> io::Result<()> {
    let mut chunk = vec![0; if eager { BLOCK } else { 0 }];
    let mut rest = Vec::new();
    loop {
        let mut block = std::mem::take(&mut rest);
        let old = block.len();
        let got = if eager {
            let n = loop {
                match input.read(&mut chunk) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    other => break other?,
                }
            };
            block.extend_from_slice(&chunk[..n]);
            n
        } else {
            block.reserve(BLOCK);
            (&mut input).take(BLOCK as u64).read_to_end(&mut block)?
        };
        if got == 0 {
            if !block.is_empty() {
                send(block);
            }
            return Ok(());
        }
        if u32::try_from(block.len()).is_err() {
            return Err(io::Error::other("a line is longer than 4 GiB"));
        }
        match block[old..].iter().rposition(|&b| b == separator) {
            Some(at) => {
                rest = block.split_off(old + at + 1);
                send(block);
            }
            None => rest = block,
        }
    }
}

/// Takes the first `count` lines off a block; returns how many are still to be taken from the next ones.
fn drop_lines(block: &mut Vec<u8>, separator: u8, mut count: usize) -> usize {
    let mut at = 0;
    while count > 0 && at < block.len() {
        at = find2(&block[at..], separator, separator).map_or(block.len(), |i| at + i + 1);
        count -= 1;
    }
    block.drain(..at);
    count
}

/// Reads on this thread and ranks on all processors; `done` gets every block with its number, in no particular order.
fn rank_all(opts: &Opts, pattern: &Pattern, input: impl Read, eager: bool, done: impl Fn(usize, Block) + Sync) -> io::Result<()> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (tx, rx) = mpsc::sync_channel::<(usize, usize, Vec<u8>)>(threads * 2);
    let rx = Mutex::new(rx);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut work = Work::default();
                loop {
                    // the lock is held only while waiting for the next block
                    let next = rx.lock().expect("a search thread failed").recv();
                    let Ok((n, first, data)) = next else { return };
                    done(n, rank_block(opts, pattern, first, data, &mut work));
                }
            });
        }
        let separator = if opts.read0 { 0 } else { b'\n' };
        let numbered = opts.accept_nth.iter().any(|p| matches!(p, Part::Index));
        // `{n}` counts the header lines too
        let (mut n, mut lines, mut headers) = (0, opts.header_lines, opts.header_lines);
        let read = read_blocks(input, separator, eager, |mut block| {
            if headers > 0 {
                headers = drop_lines(&mut block, separator, headers);
                if block.is_empty() {
                    return;
                }
            }
            let before = lines;
            if numbered {
                lines += block.split(|&b| b == separator).count() - usize::from(block.last() == Some(&separator));
            }
            tx.send((n, before, block)).expect("every search thread has gone");
            n += 1;
        });
        drop(tx);
        read
    })
}

/// Reads all of the input and ranks it. The blocks come back in the order they should be merged.
pub fn search(opts: &Opts, pattern: &Pattern, input: impl Read) -> io::Result<Vec<Block>> {
    let done = Mutex::new(Vec::new());
    rank_all(opts, pattern, input, false, |n, block| done.lock().expect("a search thread failed").push((n, block)))?;
    let mut done = done.into_inner().expect("a search thread failed");
    done.sort_unstable_by_key(|d| d.0);
    if opts.tac {
        done.reverse();
    }
    Ok(done.into_iter().map(|d| d.1).collect())
}

/// Whether matches can be printed while the input is still arriving: nothing has to be put in order.
pub fn streams(opts: &Opts, pattern: &Pattern) -> bool {
    !opts.tac && !pattern.sorts()
}

/// Prints the matches to standard output as the input arrives and counts them. Ends the process when it cannot write:
/// the reader may be waiting for input that never ends.
pub fn stream(opts: &Opts, pattern: &Pattern, input: impl Read) -> io::Result<usize> {
    let (tx, rx) = mpsc::sync_channel::<(usize, Block)>(64);
    std::thread::scope(|s| {
        let writer = s.spawn(move || {
            let mut out = io::stdout().lock();
            let mut early = BTreeMap::new();
            let (mut next, mut found) = (0, 0);
            for (n, block) in rx {
                early.insert(n, block);
                while let Some(block) = early.remove(&next) {
                    next += 1;
                    if block.hits.is_empty() {
                        continue;
                    }
                    found += block.hits.len();
                    match print(opts, pattern, std::slice::from_ref(&block), &mut out) {
                        Ok(()) => {}
                        Err(e) if e.kind() == ErrorKind::BrokenPipe => std::process::exit(0),
                        Err(e) => {
                            eprintln!("fzf: cannot write: {e}");
                            std::process::exit(2);
                        }
                    }
                }
            }
            found
        });
        let read = rank_all(opts, pattern, input, true, move |n, block| tx.send((n, block)).expect("the writer has gone"));
        let found = writer.join().expect("the writer failed");
        read.map(|()| found)
    })
}

pub fn count(blocks: &[Block]) -> usize {
    blocks.iter().map(|b| b.hits.len()).sum()
}

/// Writes the matching lines in rank order.
pub fn print(opts: &Opts, pattern: &Pattern, blocks: &[Block], out: &mut impl Write) -> io::Result<()> {
    let end = if opts.print0 { 0 } else { b'\n' };
    let mut buf = Vec::with_capacity(BLOCK + 4096);
    let numbered = opts.accept_nth.iter().any(|p| matches!(p, Part::Index));
    let mut emit = |block: &Block, hit: &Hit, out: &mut dyn Write| -> io::Result<()> {
        let line = &block.data[hit.start as usize..(hit.start + hit.len) as usize];
        if !opts.accept_nth.is_empty() {
            let separator = if opts.read0 { 0 } else { b'\n' };
            let index = if numbered { block.first + block.data[..hit.start as usize].iter().filter(|&&b| b == separator).count() } else { 0 };
            pattern.accepted(line, index, &mut buf);
        } else if opts.ansi && line.contains(&0x1b) {
            buf.extend_from_slice(&ansi::strip(line));
        } else {
            buf.extend_from_slice(line);
        }
        buf.push(end);
        if buf.len() >= BLOCK {
            out.write_all(&buf)?;
            buf.clear();
        }
        Ok(())
    };
    if pattern.sorts() {
        // merge the sorted blocks; of equal ranks the earlier block goes first
        let mut at = vec![0; blocks.len()];
        let mut heads: BinaryHeap<Reverse<(u64, usize)>> =
            blocks.iter().enumerate().filter_map(|(b, block)| Some(Reverse((block.hits.first()?.key, b)))).collect();
        while let Some(Reverse((key, b))) = heads.pop() {
            let block = &blocks[b];
            while let Some(hit) = block.hits.get(at[b]).filter(|h| h.key == key) {
                emit(block, hit, out)?;
                at[b] += 1;
            }
            if let Some(hit) = block.hits.get(at[b]) {
                heads.push(Reverse((hit.key, b)));
            }
        }
    } else {
        for block in blocks {
            for hit in &block.hits {
                emit(block, hit, out)?;
            }
        }
    }
    out.write_all(&buf)?;
    out.flush()
}
