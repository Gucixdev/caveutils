//! The filter: reads the input in blocks and has them split into lines and ranked while the reading goes on. There is
//! no list of items; a result is a place in its block.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::{self, Read, Write};
use std::sync::{Mutex, mpsc};

use crate::ansi;
use crate::opts::Opts;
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
}

fn rank_block(opts: &Opts, pattern: &Pattern, data: Vec<u8>, work: &mut Work) -> Block {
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
    Block { data, hits }
}

/// Cuts the input into blocks that end after a separator and hands them out. A block is longer than `BLOCK` only when a
/// line is.
fn read_blocks(mut input: impl Read, separator: u8, mut send: impl FnMut(Vec<u8>)) -> io::Result<()> {
    let mut rest = Vec::new();
    loop {
        let mut block = std::mem::take(&mut rest);
        let old = block.len();
        block.reserve(BLOCK);
        if (&mut input).take(BLOCK as u64).read_to_end(&mut block)? == 0 {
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

/// Reads all of the input and ranks it. The blocks come back in the order they should be merged.
pub fn search(opts: &Opts, pattern: &Pattern, input: impl Read) -> io::Result<Vec<Block>> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (tx, rx) = mpsc::sync_channel::<(usize, Vec<u8>)>(threads * 2);
    let rx = Mutex::new(rx);
    let mut done: Vec<(usize, Block)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut work = Work::default();
                    let mut done = Vec::new();
                    loop {
                        // the lock is held only while waiting for the next block
                        let next = rx.lock().expect("a search thread failed").recv();
                        let Ok((n, data)) = next else { return done };
                        done.push((n, rank_block(opts, pattern, data, &mut work)));
                    }
                })
            })
            .collect();
        let mut n = 0;
        let read = read_blocks(input, if opts.read0 { 0 } else { b'\n' }, |block| {
            tx.send((n, block)).expect("every search thread has gone");
            n += 1;
        });
        drop(tx);
        let done: Vec<_> = workers.into_iter().flat_map(|w| w.join().expect("a search thread failed")).collect();
        read.map(|()| done)
    })?;
    done.sort_unstable_by_key(|d| d.0);
    if opts.tac {
        done.reverse();
    }
    Ok(done.into_iter().map(|d| d.1).collect())
}

pub fn count(blocks: &[Block]) -> usize {
    blocks.iter().map(|b| b.hits.len()).sum()
}

/// Writes the matching lines in rank order.
pub fn print(opts: &Opts, pattern: &Pattern, blocks: &[Block], out: &mut impl Write) -> io::Result<()> {
    let end = if opts.print0 { 0 } else { b'\n' };
    let mut buf = Vec::with_capacity(BLOCK + 4096);
    let mut emit = |block: &Block, hit: &Hit, out: &mut dyn Write| -> io::Result<()> {
        let line = &block.data[hit.start as usize..(hit.start + hit.len) as usize];
        if opts.ansi && line.contains(&0x1b) {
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
