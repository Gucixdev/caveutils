//! An fzf-compatible fuzzy finder, ported from the C version in `../fzf`.

mod algo;
mod ansi;
mod bind;
mod draw;
mod frame;
mod history;
mod items;
mod keys;
mod matcher;
mod normtab;
mod opts;
mod pattern;
mod regex;
mod placeholder;
mod preview;
mod runner;
mod scan;
mod screen;
mod search;
mod term;
mod theme;
mod typo;
mod ui;
mod width;
mod window;

use std::io::{self, IsTerminal, Read, Write};
use std::process::{Child, Command, ExitCode, Stdio};

use opts::{Opts, Parsed};
use pattern::Pattern;

/// The command of a `reload` bound to `start`: without an interface it runs as it is written.
fn started(opts: &Opts, command: &str) -> io::Result<Child> {
    let shell = ui::shell(opts);
    Command::new(&shell[0]).args(&shell[1..]).arg(command).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

fn filter(opts: &Opts, query: &[u8]) -> Result<ExitCode, String> {
    let mut child = None;
    let input: Box<dyn Read> = match &opts.start_reload {
        Some((command, _)) => {
            let mut started = started(opts, command).map_err(|e| format!("cannot run the command of reload: {e}"))?;
            let output = started.stdout.take().ok_or("the command of reload has no output")?;
            child = Some(started);
            Box::new(output)
        }
        None => {
            let stdin = io::stdin();
            if stdin.is_terminal() {
                items::from_terminal(opts.walker.clone(), if opts.read0 { 0 } else { b'\n' }).map_err(|e| format!("cannot read the input: {e}"))?
            } else {
                Box::new(stdin.lock())
            }
        }
    };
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
        search::stream(opts, &pattern, input).map_err(cannot_read)?
    } else {
        let blocks = search::search(opts, &pattern, input).map_err(cannot_read)?;
        written(echo().and_then(|()| search::print(opts, &pattern, &blocks, &mut io::stdout().lock())))?;
        search::count(&blocks)
    };
    if let Some(mut child) = child {
        let _ = child.wait();
    }
    Ok(ExitCode::from(if found == 0 { 1 } else { 0 }))
}

fn run() -> Result<ExitCode, String> {
    let parsed = match opts::parse(std::env::var_os("FZF_DEFAULT_OPTS"), std::env::args_os().skip(1)) {
        Ok(parsed) => parsed,
        // what is wrong with the options is said without the name of the program, as the original says it
        Err(message) => {
            eprintln!("{message}");
            return Ok(ExitCode::from(2));
        }
    };
    let opts = match parsed {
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
