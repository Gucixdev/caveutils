//! An fzf-compatible fuzzy finder, ported from the C version in `../fzf`. So far only the filter mode (`-f`).

mod algo;
mod ansi;
mod normtab;
mod opts;
mod pattern;
mod scan;
mod search;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use opts::{Opts, Parsed};
use pattern::Pattern;

fn filter(opts: &Opts, query: &[u8]) -> Result<ExitCode, String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("no input to filter (pipe candidates to fzf -f)".into());
    }
    let pattern = Pattern::new(opts, query);
    let blocks = search::search(opts, &pattern, stdin.lock()).map_err(|e| format!("cannot read the input: {e}"))?;
    let mut out = io::stdout().lock();
    let mut print = || {
        if opts.print_query {
            out.write_all(query)?;
            out.write_all(if opts.print0 { b"\0" } else { b"\n" })?;
        }
        search::print(opts, &pattern, &blocks, &mut out)
    };
    match print() {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => return Err(format!("cannot write: {e}")),
        _ => {}
    }
    Ok(ExitCode::from(if search::count(&blocks) == 0 { 1 } else { 0 }))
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
