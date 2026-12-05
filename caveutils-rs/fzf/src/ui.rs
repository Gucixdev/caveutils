//! The interface: what is typed, what is chosen, and the loop that waits for the terminal, the input and the search.
//! The picture is made in `draw`. Ported from `fzf/ui.c` and `fzf/act.c`.

use std::collections::HashMap;
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::draw::{self, ListArea};
use crate::items::{self, Chunk, Feed};
use crate::keys::{self, ALT, CTRL, Code, Input, Key, SHIFT};
use crate::matcher::{Matcher, Matches};
use crate::opts::{Layout, Opts};
use crate::pattern::Pattern;
use crate::screen::Screen;
use crate::term::{self, Tty};
use crate::theme::{self, Theme};

/// A search that is done within this time after typing is drawn together with what was typed.
const SOON: Duration = Duration::from_millis(8);
/// No more than one picture in this time for input and results that arrive on their own.
const FRAME: Duration = Duration::from_millis(16);
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

pub struct Ui {
    pub opts: Arc<Opts>,
    pub theme: Theme,
    pub query: Vec<char>,
    /// The place of the cursor in the query.
    pub cursor: usize,
    /// How many characters of a long query are scrolled out of sight.
    pub query_off: usize,
    killed: Vec<char>,
    chunks: Vec<Arc<Chunk>>,
    pub total: usize,
    /// The `--header-lines`.
    pub headers: Vec<Vec<u8>>,
    pub reading: bool,
    matcher: Matcher,
    pub matches: Matches,
    /// The query and the number of chunks of the last search asked for, and the number of its answer.
    asked: Option<(Vec<u8>, usize, u64)>,
    searching: bool,
    /// The line under the pointer and the first line shown, as places in the results.
    pub current: usize,
    pub top: usize,
    /// The chosen lines by their number, with the order they were chosen in.
    pub selected: HashMap<usize, u64>,
    choices: u64,
    pub screen: Screen,
    pub list: ListArea,
    clicked: Option<(usize, Instant)>,
    pub started: Instant,
}

enum Outcome {
    /// With the name of the `--expect` key that did it.
    Accept(Option<String>),
    Abort,
}

fn theme_of(opts: &Opts) -> Result<Theme, String> {
    let no_color = opts.no_color || std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let mut theme = if no_color { Theme::plain() } else { Theme::of_terminal() };
    if !no_color {
        if let Some(spec) = theme::from_file() {
            theme.apply(&spec).map_err(|e| format!("theme file: {e}"))?;
        }
        for spec in &opts.colors {
            theme.apply(spec)?;
        }
    }
    if !opts.bold {
        theme.without_bold();
    }
    Ok(theme.resolve())
}

impl Ui {
    fn query_bytes(&self) -> Vec<u8> {
        self.query.iter().collect::<String>().into_bytes()
    }

    /// Asks for a search when the query changed, or when there is new input and no search is under way.
    fn search(&mut self) {
        let query = self.query_bytes();
        let wanted = match &self.asked {
            None => true,
            Some((asked, chunks, _)) => *asked != query || (!self.searching && *chunks != self.chunks.len()),
        };
        if wanted {
            let id = self.matcher.search(&query, &self.chunks);
            self.asked = Some((query, self.chunks.len(), id));
            self.searching = true;
        }
    }

    fn receive(&mut self, matches: Matches) {
        let Some((_, chunks, id)) = self.asked else { return };
        if matches.id != id {
            return;
        }
        // the pointer stays at its place in the results, whatever is there now
        self.searching = matches.chunks() < chunks;
        self.matches = matches;
        self.current = self.current.min(self.matches.found.saturating_sub(1));
    }

    fn receive_all(&mut self) -> bool {
        let mut any = false;
        while let Ok(m) = self.matcher.results.try_recv() {
            self.receive(m);
            any = true;
        }
        any
    }

    /// Waits for the results of what has been typed, for at most `limit`.
    fn settle(&mut self, limit: Option<Duration>) {
        let since = Instant::now();
        loop {
            self.search();
            if !self.searching || term::stopped() {
                return;
            }
            let wait = match limit {
                Some(limit) => match limit.checked_sub(since.elapsed()) {
                    Some(left) => left,
                    None => return,
                },
                None => Duration::from_millis(50),
            };
            match self.matcher.results.recv_timeout(wait) {
                Ok(m) => self.receive(m),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn take(&mut self, feed: &Receiver<Feed>) -> Result<bool, String> {
        let mut any = false;
        while let Ok(message) = feed.try_recv() {
            any = true;
            match message {
                Feed::Header(line) => self.headers.push(line),
                Feed::Chunk(chunk) => {
                    self.total += chunk.len();
                    self.chunks.push(chunk);
                }
                Feed::Done(None) => self.reading = false,
                Feed::Done(Some(error)) => return Err(error),
            }
        }
        Ok(any)
    }

    /* ----------------------------------------------------------------------------------------------------- editing */

    fn insert(&mut self, text: impl IntoIterator<Item = char>) {
        if self.opts.no_input {
            return;
        }
        for c in text {
            self.query.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    /// Takes out the characters between the cursor and `to`; `keep` saves them for ctrl-y.
    fn remove(&mut self, to: usize, keep: bool) {
        let (from, to) = (self.cursor.min(to), self.cursor.max(to));
        if from == to {
            return;
        }
        let gone: Vec<char> = self.query.drain(from..to).collect();
        if keep {
            self.killed = gone;
        }
        self.cursor = from;
    }

    fn word_start(&self, is_word: impl Fn(char) -> bool) -> usize {
        let mut at = self.cursor;
        while at > 0 && !is_word(self.query[at - 1]) {
            at -= 1;
        }
        while at > 0 && is_word(self.query[at - 1]) {
            at -= 1;
        }
        at
    }

    fn word_end(&self) -> usize {
        let mut at = self.cursor;
        while at < self.query.len() && !word(self.query[at]) {
            at += 1;
        }
        while at < self.query.len() && word(self.query[at]) {
            at += 1;
        }
        at
    }

    /* -------------------------------------------------------------------------------------------------------- list */

    /// Moves the pointer by so many places in the results. With `--cycle` it goes round from either end.
    fn step(&mut self, by: isize, cycle: bool) {
        let n = self.matches.found;
        if n == 0 {
            return;
        }
        let cycle = cycle && self.opts.cycle;
        self.current = if cycle && by < 0 && self.current == 0 {
            n - 1
        } else if cycle && by > 0 && self.current == n - 1 {
            0
        } else {
            self.current.saturating_add_signed(by).min(n - 1)
        };
    }

    /// Up on the screen, which in the default layout is towards the worse matches.
    fn up(&mut self, by: isize, cycle: bool) {
        self.step(if self.opts.layout == Layout::Default { by } else { -by }, cycle);
    }

    fn page(&self) -> isize {
        self.list.rows.saturating_sub(1).max(1) as isize
    }

    fn toggle(&mut self) {
        let Some((id, _)) = self.matches.get(self.current) else { return };
        if self.selected.remove(&id).is_none() && self.selected.len() < self.opts.multi {
            self.choices += 1;
            self.selected.insert(id, self.choices);
        }
    }

    /* -------------------------------------------------------------------------------------------------------- keys */

    fn key(&mut self, key: Key) -> Option<Outcome> {
        if let Some((_, name)) = self.opts.expect.iter().find(|(k, _)| *k == key) {
            let name = name.clone();
            self.settle(None);
            return Some(Outcome::Accept(Some(name)));
        }
        let multi = self.opts.multi > 0;
        match (key.code, key.mods) {
            (Code::Char('c' | 'g' | 'q'), CTRL) | (Code::Esc, 0) => return Some(Outcome::Abort),
            (Code::Enter, 0) => {
                self.settle(None);
                return Some(Outcome::Accept(None));
            }
            (Code::Char('d'), CTRL) if self.query.is_empty() => return Some(Outcome::Abort),
            (Code::Char('d'), CTRL) | (Code::Delete, 0) => {
                if self.cursor < self.query.len() {
                    self.remove(self.cursor + 1, false);
                }
            }
            (Code::Char('h'), CTRL) | (Code::Backspace, 0) => self.remove(self.cursor.saturating_sub(1), false),
            (Code::Char('a'), CTRL) | (Code::Home, 0) => self.cursor = 0,
            (Code::Char('e'), CTRL) | (Code::End, 0) => self.cursor = self.query.len(),
            (Code::Char('b'), CTRL) | (Code::Left, 0) => self.cursor = self.cursor.saturating_sub(1),
            (Code::Char('f'), CTRL) | (Code::Right, 0) => self.cursor = (self.cursor + 1).min(self.query.len()),
            (Code::Char('b'), ALT) | (Code::Left, SHIFT) => self.cursor = self.word_start(word),
            (Code::Char('f'), ALT) | (Code::Right, SHIFT) => self.cursor = self.word_end(),
            (Code::Char('d'), ALT) => self.remove(self.word_end(), true),
            (Code::Backspace, ALT) => self.remove(self.word_start(word), true),
            (Code::Char('w'), CTRL) => self.remove(self.word_start(|c| !c.is_whitespace()), true),
            (Code::Char('u'), CTRL) => self.remove(0, true),
            (Code::Char('y'), CTRL) => self.insert(self.killed.clone()),
            (Code::Char('l'), CTRL) => self.screen.forget(),
            (Code::Char('k' | 'p'), CTRL) | (Code::Up, 0) => {
                self.settle(None);
                self.up(1, true);
            }
            (Code::Char('j' | 'n'), CTRL) | (Code::Down, 0) => {
                self.settle(None);
                self.up(-1, true);
            }
            (Code::PageUp, 0) => {
                self.settle(None);
                self.up(self.page(), false);
            }
            (Code::PageDown, 0) => {
                self.settle(None);
                self.up(-self.page(), false);
            }
            (Code::Tab, 0) if multi => {
                self.settle(None);
                self.toggle();
                self.up(-1, true);
            }
            (Code::BackTab, 0) if multi => {
                self.settle(None);
                self.toggle();
                self.up(1, true);
            }
            (Code::Char(c), 0) if !c.is_control() => self.insert([c]),
            _ => {}
        }
        None
    }

    fn mouse(&mut self, key: Key, row: usize) -> Option<Outcome> {
        match key.code {
            Code::ScrollUp => self.up(1, false),
            Code::ScrollDown => self.up(-1, false),
            Code::Click | Code::RightClick => {
                self.settle(None);
                let place = self.list.place(row, self.top).filter(|&p| p < self.matches.found)?;
                self.current = place;
                if key.code == Code::RightClick {
                    if self.opts.multi > 0 {
                        self.toggle();
                    }
                } else if self.clicked.is_some_and(|(r, when)| r == row && when.elapsed() < DOUBLE_CLICK) {
                    return Some(Outcome::Accept(None));
                } else {
                    self.clicked = Some((row, Instant::now()));
                }
            }
            _ => {}
        }
        None
    }

    fn handle(&mut self, input: Input, top_row: usize) -> Option<Outcome> {
        match input {
            Input::Key(key) => self.key(key),
            Input::Mouse(key, _, row) => self.mouse(key, row.checked_sub(top_row)?),
            // pasted text only fills the query, as in the C version; the original runs pasted control bytes as keys
            Input::Paste(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                self.insert(text.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).filter(|c| !c.is_control()));
                None
            }
            Input::Cursor(..) => None,
        }
    }

    /* ------------------------------------------------------------------------------------------------------ output */

    fn print(&mut self, expected: Option<String>, out: &mut impl Write) -> io::Result<bool> {
        let opts = self.opts.clone();
        let end: &[u8] = if opts.print0 { b"\0" } else { b"\n" };
        let query = self.query_bytes();
        let pattern = Pattern::new(&opts, &query);
        let mut text = Vec::new();
        if opts.print_query {
            text.extend_from_slice(&query);
            text.extend_from_slice(end);
        }
        if !opts.expect.is_empty() {
            text.extend_from_slice(expected.unwrap_or_default().as_bytes());
            text.extend_from_slice(end);
        }
        let mut chosen: Vec<(u64, usize)> = self.selected.iter().map(|(&id, &order)| (order, id)).collect();
        chosen.sort_unstable();
        let mut any = !chosen.is_empty();
        for (_, id) in chosen {
            let chunk = &self.chunks[self.chunks.partition_point(|c| c.first <= id) - 1];
            pattern.accepted(chunk.line(id - chunk.first), opts.header_lines + id, &mut text);
            text.extend_from_slice(end);
        }
        if !any {
            if let Some((id, line)) = self.matches.get(self.current) {
                pattern.accepted(line, opts.header_lines + id, &mut text);
                text.extend_from_slice(end);
                any = true;
            }
        }
        out.write_all(&text)?;
        out.flush()?;
        Ok(any)
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric()
}

/// The terminal and where on it the interface is.
struct Window {
    tty: Tty,
    /// The terminal row of the first row of the interface.
    top: usize,
    shown: bool,
    /// Typed but not yet understood.
    typed: Vec<u8>,
}

impl Window {
    /// Switches the terminal over: to the other screen, or with `--height` to some rows below the cursor.
    fn open(&mut self, ui: &mut Ui) -> io::Result<()> {
        let (rows, columns) = self.tty.size();
        let mut on = Vec::new();
        let mut off = Vec::new();
        let height = match ui.opts.height {
            None => {
                if !std::env::var("TERM").is_ok_and(|t| t.starts_with("linux")) {
                    on.extend_from_slice(b"\x1b[?1049h");
                    off.extend_from_slice(b"\x1b[?1049l");
                }
                rows
            }
            Some(_) => {
                let height = draw::height(ui, rows);
                let (mut row, column) = self.cursor_position()?;
                if column > 1 {
                    on.extend_from_slice(b"\r\n");
                    row = (row + 1).min(rows);
                }
                on.push(b'\r');
                on.resize(on.len() + height - 1, b'\n');
                self.top = (row - 1 + height).min(rows).saturating_sub(height);
                height
            }
        };
        on.extend_from_slice(b"\x1b[?7l\x1b[?2004h");
        let mut undo = Vec::new();
        if ui.opts.mouse {
            on.extend_from_slice(b"\x1b[?1000h\x1b[?1006h");
            undo.extend_from_slice(b"\x1b[?1006l\x1b[?1000l");
        }
        undo.extend_from_slice(b"\x1b[?2004l\x1b[?7h\x1b[?25h\x1b[0m");
        undo.append(&mut off);
        self.tty.switch(&on, &undo)?;
        ui.screen.resize(columns, height);
        self.shown = true;
        Ok(())
    }

    /// Row and column of the terminal's cursor, from 1; the first ones when the terminal does not say.
    fn cursor_position(&mut self) -> io::Result<(usize, usize)> {
        self.tty.send(b"\x1b[6n")?;
        let since = Instant::now();
        while since.elapsed() < Duration::from_millis(500) && !term::stopped() {
            self.tty.wait(Some(Duration::from_millis(50)), &mut self.typed)?;
            let mut at = 0;
            while let Some((used, input)) = keys::decode(&self.typed[at..], false) {
                if let Some(Input::Cursor(row, column)) = input {
                    self.typed.drain(at..at + used);
                    return Ok((row.max(1), column));
                }
                at += used;
            }
        }
        Ok((1, 1))
    }

    fn resize(&mut self, ui: &mut Ui) -> io::Result<()> {
        let (rows, columns) = self.tty.size();
        let height = match ui.opts.height {
            None => rows,
            Some(_) => {
                let height = draw::height(ui, rows);
                self.top = self.top.min(rows - height.min(rows));
                self.tty.send(format!("\x1b[{};1H\x1b[J", self.top + 1).as_bytes())?;
                height
            }
        };
        ui.screen.resize(columns, height);
        Ok(())
    }

    fn paint(&mut self, ui: &mut Ui, out: &mut Vec<u8>) -> io::Result<()> {
        let cursor = draw::draw(ui);
        ui.screen.present(self.top, cursor, out);
        self.tty.send(out)
    }

    /// Gives the terminal back; what `--height` drew is taken off the screen.
    fn close(&mut self, ui: &Ui) -> io::Result<()> {
        if self.shown && ui.opts.height.is_some() {
            let mut clear = Vec::new();
            for y in 0..ui.screen.height {
                let _ = write!(clear, "\x1b[{};1H\x1b[2K", self.top + y + 1);
            }
            let _ = write!(clear, "\x1b[{};1H", self.top + 1);
            // before the modes are undone, while the cursor is still ours
            self.tty.send(b"\x1b[0m")?;
            self.tty.send(&clear)?;
        }
        self.tty.restore();
        Ok(())
    }
}

fn session(ui: &mut Ui, window: &mut Window, feed: &Receiver<Feed>) -> Result<Outcome, String> {
    let lost = |e: io::Error| format!("the terminal failed: {e}");
    let opts = ui.opts.clone();
    // not to be drawn before the input is read and searched
    let mut holding = opts.select_1 || opts.exit_0 || opts.sync;
    let fitting = opts.height.is_some_and(|h| h.fit);
    let mut painted = Instant::now();
    let mut out = Vec::new();
    // whether the last wait ended with something typed or escape bytes ran out of patience
    let mut urgent = true;
    let mut partial_since: Option<Instant> = None;
    loop {
        let news = ui.take(feed)?;
        let results = ui.receive_all();
        ui.search();

        if holding && !ui.reading {
            ui.settle(None);
            if opts.select_1 && ui.matches.found == 1 {
                return Ok(Outcome::Accept(None));
            }
            if opts.exit_0 && ui.matches.found == 0 {
                return Ok(Outcome::Accept(None));
            }
            holding = false;
            urgent = true;
        }

        // what was typed
        let mut typed = false;
        loop {
            let flush = partial_since.is_some_and(|s| s.elapsed() >= Duration::from_millis(keys::patience_ms(&window.typed)));
            let Some((used, input)) = keys::decode(&window.typed, flush) else { break };
            window.typed.drain(..used);
            partial_since = None;
            if let Some(input) = input {
                typed = true;
                if let Some(outcome) = ui.handle(input, window.top) {
                    return Ok(outcome);
                }
            }
        }
        if !window.typed.is_empty() && partial_since.is_none() {
            partial_since = Some(Instant::now());
        }
        if typed {
            ui.settle(Some(SOON));
        }
        if term::stopped() {
            return Ok(Outcome::Abort);
        }
        if term::resized() && window.shown {
            window.resize(ui).map_err(lost)?;
            urgent = true;
        }

        // the picture
        let ready = !holding && !(fitting && !window.shown && ui.reading && ui.started.elapsed() < Duration::from_secs(1));
        let mut timeout = None;
        if ready {
            let due = !window.shown || typed || urgent || painted.elapsed() >= FRAME;
            if due {
                if !window.shown {
                    ui.settle(Some(SOON));
                    window.open(ui).map_err(lost)?;
                }
                window.paint(ui, &mut out).map_err(lost)?;
                painted = Instant::now();
                urgent = false;
            } else if news || results {
                timeout = Some(FRAME.saturating_sub(painted.elapsed()));
            }
            if ui.reading {
                // the spinner turns
                timeout = Some(timeout.unwrap_or(Duration::from_millis(100)));
            }
        } else if fitting && !holding {
            timeout = Some(Duration::from_millis(50));
        }
        if !window.typed.is_empty() {
            timeout = Some(Duration::from_millis(keys::patience_ms(&window.typed)));
        }
        // whatever arrived while this was going on has left a wake-up behind
        window.tty.wait(timeout, &mut window.typed).map_err(lost)?;
    }
}

pub fn run(opts: Opts) -> Result<ExitCode, String> {
    if let Some(name) = opts.unported.first() {
        return Err(format!("--{name} is not ported yet"));
    }
    let opts = Arc::new(opts);
    let theme = theme_of(&opts)?;
    let no_terminal = |e: io::Error| format!("cannot use the terminal: {e}");
    let (mut tty, waker) = Tty::open().map_err(no_terminal)?;
    tty.raw().map_err(no_terminal)?;
    let (to, feed) = mpsc::channel();
    let matcher = Matcher::start(opts.clone(), waker.try_clone().map_err(no_terminal)?);
    items::start(if opts.read0 { 0 } else { b'\n' }, opts.header_lines, to, waker);
    let query: Vec<char> = String::from_utf8_lossy(&opts.query).chars().collect();
    let mut ui = Ui {
        theme,
        cursor: query.len(),
        query_off: 0,
        query,
        killed: Vec::new(),
        chunks: Vec::new(),
        total: 0,
        headers: Vec::new(),
        reading: true,
        matcher,
        matches: Matches::default(),
        asked: None,
        searching: false,
        current: 0,
        top: 0,
        selected: HashMap::new(),
        choices: 0,
        screen: Screen::default(),
        list: ListArea::default(),
        clicked: None,
        started: Instant::now(),
        opts,
    };
    let mut window = Window { tty, top: 0, shown: false, typed: Vec::new() };
    let outcome = session(&mut ui, &mut window, &feed);
    let closed = window.close(&ui);
    let outcome = outcome?;
    closed.map_err(|e| format!("the terminal failed: {e}"))?;
    match outcome {
        Outcome::Abort => Ok(ExitCode::from(130)),
        Outcome::Accept(expected) => match ui.print(expected, &mut io::stdout().lock()) {
            Ok(any) => Ok(ExitCode::from(if any { 0 } else { 1 })),
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
            Err(e) => Err(format!("cannot write: {e}")),
        },
    }
}
