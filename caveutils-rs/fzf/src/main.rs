//! An fzf-compatible fuzzy finder, ported from the C version in `../fzf`. So far only the filter mode (`-f`).

mod algo;
mod ansi;
mod normtab;
mod opts;
mod pattern;

use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

use opts::{Opts, Parsed};
use pattern::{Item, Pattern};

fn print(opts: &Opts, query: &[u8], items: &[Item], hits: &[usize]) -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let end: &[u8] = if opts.print0 { b"\0" } else { b"\n" };
    if opts.print_query {
        out.write_all(query)?;
        out.write_all(end)?;
    }
    for &i in hits {
        if opts.ansi && items[i].orig.contains(&0x1b) {
            out.write_all(&ansi::strip(items[i].orig))?;
        } else {
            out.write_all(items[i].orig)?;
        }
        out.write_all(end)?;
    }
    out.flush()
}

fn filter(opts: &Opts, query: &[u8]) -> Result<ExitCode, String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("no input to filter (pipe candidates to fzf -f)".into());
    }
    let mut data = Vec::new();
    stdin.lock().read_to_end(&mut data).map_err(|e| format!("cannot read the input: {e}"))?;
    let separator = if opts.read0 { 0 } else { b'\n' };
    let body = data.strip_suffix(&[separator]).unwrap_or(&data);
    let items: Vec<Item> = if data.is_empty() { Vec::new() } else { body.split(|&b| b == separator).map(|line| Item::new(opts, line)).collect() };
    let hits = Pattern::new(opts, query).search(&items);
    match print(opts, query, &items, &hits) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => return Err(format!("cannot write: {e}")),
        _ => {}
    }
    Ok(ExitCode::from(if hits.is_empty() { 1 } else { 0 }))
}

fn run() -> Result<ExitCode, String> {
    let opts = match opts::parse(std::env::var_os("FZF_DEFAULT_OPTS"), std::env::args_os().skip(1))? {
        Parsed::Say(text) => {
            let _ = writeln!(io::stdout(), "{text}");
            return Ok(ExitCode::SUCCESS);
        }
        Parsed::Run(opts) => opts,
    };
    match &opts.filter {
        Some(query) => filter(&opts, query),
        None => Err("the interactive interface is not ported yet; only -f QUERY works".into()),
    }
}

fn main() -> ExitCode {
    run().unwrap_or_else(|message| {
        eprintln!("fzf: {message}");
        ExitCode::from(2)
    })
}
