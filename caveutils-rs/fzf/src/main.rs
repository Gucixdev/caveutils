//! An fzf-compatible fuzzy finder, ported from the C version in `../fzf`.

mod algo;
mod ansi;
mod draw;
mod items;
mod keys;
mod matcher;
mod normtab;
mod opts;
mod pattern;
mod placeholder;
mod preview;
mod runner;
mod scan;
mod screen;
mod search;
mod term;
mod theme;
mod ui;
mod width;
mod window;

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
    let cannot_read = |e| format!("cannot read the input: {e}");
    let echo = || -> io::Result<()> {
        if !opts.print_query {
            return Ok(());
        }
        let mut out = io::stdout().lock();
        out.write_all(query)?;
        out.write_all(if opts.print0 { b"\0" } else { b"\n" })?;
        out.flush()
    };
    let written = |result: io::Result<()>| match result {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(format!("cannot write: {e}")),
        _ => Ok(()),
    };
    let found = if search::streams(opts, &pattern) {
        written(echo())?;
        search::stream(opts, &pattern, stdin.lock()).map_err(cannot_read)?
    } else {
        let blocks = search::search(opts, &pattern, stdin.lock()).map_err(cannot_read)?;
        written(echo().and_then(|()| search::print(opts, &pattern, &blocks, &mut io::stdout().lock())))?;
        search::count(&blocks)
    };
    Ok(ExitCode::from(if found == 0 { 1 } else { 0 }))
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
        None => ui::run(*opts),
    }
}

fn main() -> ExitCode {
    run().unwrap_or_else(|message| {
        eprintln!("fzf: {message}");
        ExitCode::from(2)
    })
}
