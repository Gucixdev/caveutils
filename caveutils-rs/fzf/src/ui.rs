//! The interface: what is typed, what is chosen, and the loop that waits for the terminal, the input and the search.
//! The picture is made in `draw`. Ported from `fzf/ui.c` and `fzf/act.c`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStringExt;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::ansi;
use crate::draw::{self, ListArea};
use crate::items::{self, Chunk, Feed};
use crate::keys::{self, ALT, CTRL, Code, Input, Key, SHIFT};
use crate::matcher::{Matcher, Matches};
use crate::opts::{Field, Layout, Opts};
use crate::pattern::Pattern;
use crate::placeholder::{self, Item, Source, Wants};
use crate::preview::{self, Preview};
use crate::runner::{Job, Runner};
use crate::screen::Screen;
use crate::term::{self, Tty};
use crate::theme::{self, Theme};
use crate::window::{Placed, Rect};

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
    pub preview: Option<Preview>,
    /// How often what is chosen has changed.
    changes: u64,
    /// What the preview was last run for: the line, the changes, and the query where the command asks for it.
    previewing: Option<(Option<usize>, u64, Vec<u8>)>,
    /// There was room for the preview.
    windowed: bool,
    /// The names of what was done last and of the key that did it, and when something was typed.
    done: (&'static str, String),
    typed_at: Instant,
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
        if self.selected.remove(&id).is_some() {
            self.changes += 1;
        } else if self.selected.len() < self.opts.multi {
            self.choices += 1;
            self.changes += 1;
            self.selected.insert(id, self.choices);
        }
    }

    fn line(&self, id: usize) -> &[u8] {
        let chunk = &self.chunks[self.chunks.partition_point(|c| c.first <= id) - 1];
        chunk.line(id - chunk.first)
    }

    /// The numbers of the chosen lines, in the order they were chosen.
    fn chosen(&self) -> Vec<usize> {
        let mut chosen: Vec<(u64, usize)> = self.selected.iter().map(|(&id, &order)| (order, id)).collect();
        chosen.sort_unstable();
        chosen.into_iter().map(|(_, id)| id).collect()
    }

    /* ----------------------------------------------------------------------------------------------------- preview */

    /// Does something with the preview and the place it has on the screen.
    fn with_preview<T>(&mut self, f: impl FnOnce(&mut Preview, Option<&Placed>, &Opts, &Theme) -> T) -> Option<T> {
        let preview = self.preview.as_mut()?;
        let (_, placed) = draw::areas(&self.opts, self.screen.width, self.screen.height);
        Some(f(preview, placed.as_ref(), &self.opts, &self.theme))
    }

    fn scroll_preview(&mut self, by: isize) {
        self.with_preview(|preview, placed, opts, theme| {
            if let Some(placed) = placed {
                preview.scroll(by, placed, opts, theme);
            }
        });
    }

    /// Takes in what the command of the preview has written.
    fn receive_preview(&mut self) -> bool {
        self.with_preview(|preview, placed, opts, theme| preview.receive(placed, opts, theme)).unwrap_or(false)
    }

    fn redraw_preview(&mut self) {
        self.with_preview(|preview, placed, opts, theme| preview.resized(placed, opts, theme));
    }

    /// Runs the command of the preview again when what it is about has changed. `top` is the terminal row of the first
    /// row of the interface.
    fn refresh_preview(&mut self, top: usize) {
        let opts = self.opts.clone();
        let (Some(template), true) = (&opts.preview, self.preview.is_some()) else { return };
        // not before the results of what is in the query are there
        if self.matches.id == 0 || self.matches.query != self.query_bytes() {
            return;
        }
        let (_, placed) = draw::areas(&opts, self.screen.width, self.screen.height);
        let appeared = placed.is_some() && !self.windowed;
        self.windowed = placed.is_some();
        // a window of no size still runs its command, a hidden one does not
        if placed.is_none() && (opts.preview_window.hidden || opts.preview_window.size > 0) {
            return;
        }
        let wants = placeholder::wants(template);
        let focus = self.matches.get(self.current).map(|(id, _)| id);
        let state = (focus, self.changes, if wants.query { self.query_bytes() } else { Vec::new() });
        if !appeared && self.previewing.as_ref() == Some(&state) {
            return;
        }
        self.previewing = Some(state);
        let job = self.preview_job(template, wants, focus, placed.as_ref(), top);
        if let Some(preview) = &self.preview {
            preview.run(job);
        }
    }

    /// The command with its placeholders filled in; none when they ask for a line and there is none.
    fn preview_job(&mut self, template: &str, wants: Wants, focus: Option<usize>, placed: Option<&Placed>, top: usize) -> Option<Job> {
        let opts = self.opts.clone();
        let chosen = self.chosen();
        if wants.places && !wants.query && !wants.matched && !(wants.selected && !chosen.is_empty()) && focus.is_none() {
            return None;
        }
        let found = if wants.matched { self.matches.found } else { 0 };
        let matched: Vec<usize> = (0..found).filter_map(|at| self.matches.get(at).map(|(id, _)| id)).collect();
        let item = |id: usize| Item { index: Some(opts.header_lines + id), line: self.line(id) };
        let current = [focus.map(item).unwrap_or_default()];
        let mut selected: Vec<Item> = chosen.into_iter().map(item).collect();
        if selected.is_empty() {
            selected.push(current[0]);
        }
        let matched: Vec<Item> = matched.into_iter().map(item).collect();
        let query: String = self.query.iter().collect();
        let source = Source { query: &query, prompt: &opts.prompt, action: self.done.0, current: &current, selected: &selected, matched: &matched };
        let (command, files) = placeholder::expand(&opts, template, &source);
        let offset = preview::start_line(placed, &opts, &current);
        let env = self.environment(focus, placed, top);
        Some(Job { command, files, env, offset })
    }

    /// The `FZF_*` variables the command of the preview gets.
    fn environment(&self, focus: Option<usize>, placed: Option<&Placed>, top: usize) -> Vec<(&'static str, OsString)> {
        let o = &self.opts;
        let idle = self.typed_at.elapsed();
        let pointer = o.pointer.clone().unwrap_or_else(|| if o.unicode { "▌" } else { ">" }.into());
        let mut env: Vec<(&'static str, OsString)> = Vec::new();
        let mut set = |name: &'static str, value: String| env.push((name, value.into()));
        set("FZF_QUERY", self.query.iter().collect());
        set("FZF_ACTION", self.done.0.into());
        set("FZF_KEY", self.done.1.clone());
        set("FZF_IDLE_TIME", idle.as_secs().to_string());
        set("FZF_IDLE_TIME_MS", idle.as_millis().to_string());
        set("FZF_PROMPT", o.prompt.clone());
        set("FZF_GHOST", o.ghost.clone());
        set("FZF_POINTER", pointer);
        for name in ["FZF_PREVIEW_LABEL", "FZF_BORDER_LABEL", "FZF_LIST_LABEL", "FZF_INPUT_LABEL", "FZF_HEADER_LABEL"] {
            set(name, String::new());
        }
        set("FZF_DIRECTION", if o.layout == Layout::Default { "up" } else { "down" }.into());
        for (name, fields) in [("FZF_NTH", &o.nth), ("FZF_WITH_NTH", &o.with_nth)] {
            if !fields.is_empty() {
                set(name, written(fields));
            }
        }
        set("FZF_INPUT_STATE", if o.no_input { "hidden" } else { "enabled" }.into());
        set("FZF_TOTAL_COUNT", self.total.to_string());
        set("FZF_MATCH_COUNT", self.matches.found.to_string());
        set("FZF_SELECT_COUNT", self.selected.len().to_string());
        set("FZF_LINES", self.screen.height.to_string());
        set("FZF_COLUMNS", self.screen.width.to_string());
        set("FZF_POS", self.matches.found.min(self.current + 1).to_string());
        for name in ["FZF_CLICK_HEADER_LINE", "FZF_CLICK_HEADER_COLUMN", "FZF_CLICK_FOOTER_LINE", "FZF_CLICK_FOOTER_COLUMN"] {
            set(name, "0".into());
        }
        if let Some(Rect { x, y, width, height }) = placed.map(|p| p.inner) {
            for (name, value) in [("LINES", height), ("COLUMNS", width), ("FZF_PREVIEW_LINES", height), ("FZF_PREVIEW_COLUMNS", width), ("FZF_PREVIEW_TOP", top + y), ("FZF_PREVIEW_LEFT", x)] {
                set(name, value.to_string());
            }
        }
        if let Some(id) = focus {
            let line = self.line(id);
            let line = if o.ansi { ansi::strip(line) } else { line.to_vec() };
            if line.len() <= 64 * 1024 && !line.contains(&0) {
                env.push(("FZF_CURRENT_ITEM", OsString::from_vec(line)));
            }
        }
        env
    }

    /* -------------------------------------------------------------------------------------------------------- keys */

    fn key(&mut self, key: Key) -> Option<Outcome> {
        if let Some((_, name)) = self.opts.expect.iter().find(|(k, _)| *k == key) {
            let name = name.clone();
            self.settle(None);
            return Some(Outcome::Accept(Some(name)));
        }
        if let Some(done) = names(key) {
            self.done = done;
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
            (Code::Char('l'), CTRL) => {
                self.screen.forget();
                self.redraw_preview();
            }
            (Code::Up, SHIFT) => self.scroll_preview(-1),
            (Code::Down, SHIFT) => self.scroll_preview(1),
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

    fn mouse(&mut self, key: Key, column: usize, row: usize) -> Option<Outcome> {
        let opts = self.opts.clone();
        let (list, placed) = draw::areas(&opts, self.screen.width, self.screen.height);
        let on_list = list.holds(column, row);
        match key.code {
            Code::ScrollUp | Code::ScrollDown => {
                let up = key.code == Code::ScrollUp;
                // with the scrollbar next to it
                let on_preview = placed.is_some_and(|p| Rect { width: p.inner.width + 1, ..p.inner }.holds(column, row));
                if on_list && self.matches.found > 0 {
                    self.done = (if up { "up" } else { "down" }, "right-click".into());
                    self.up(if up { 1 } else { -1 }, false);
                } else if on_preview {
                    self.scroll_preview(if up { -1 } else { 1 });
                }
            }
            Code::Click | Code::RightClick if on_list => {
                self.done = ("mouse", if key.code == Code::Click { "click" } else { "right-click" }.into());
                self.settle(None);
                let place = self.list.place(row - list.y, self.top).filter(|&p| p < self.matches.found)?;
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
        if !matches!(input, Input::Cursor(..)) {
            self.typed_at = Instant::now();
        }
        match input {
            Input::Key(key) => self.key(key),
            Input::Mouse(key, column, row) => self.mouse(key, column, row.checked_sub(top_row)?),
            // pasted text only fills the query, as in the C version; the original runs pasted control bytes as keys
            Input::Paste(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                if let Some(last) = text.chars().last() {
                    self.done = ("bracketed-paste-end", last.to_string());
                }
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
        let chosen = self.chosen();
        let mut any = !chosen.is_empty();
        for id in chosen {
            pattern.accepted(self.line(id), opts.header_lines + id, &mut text);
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

/// The names fzf has for what a key does and for the key.
fn names(key: Key) -> Option<(&'static str, String)> {
    let action = match (key.code, key.mods) {
        (Code::Char(_), 0) => "char",
        (Code::Char('h'), CTRL) => return Some(("backward-delete-char", "ctrl-backspace".into())),
        (Code::Backspace, 0) => "backward-delete-char",
        (Code::Char('d'), CTRL) => "delete-char-eof",
        (Code::Delete, 0) => "delete-char",
        (Code::Char('a'), CTRL) | (Code::Home, 0) => "beginning-of-line",
        (Code::Char('e'), CTRL) | (Code::End, 0) => "end-of-line",
        (Code::Char('b'), CTRL) | (Code::Left, 0) => "backward-char",
        (Code::Char('f'), CTRL) | (Code::Right, 0) => "forward-char",
        (Code::Char('b'), ALT) | (Code::Left, SHIFT) => "backward-word",
        (Code::Char('f'), ALT) | (Code::Right, SHIFT) => "forward-word",
        (Code::Char('d'), ALT) => "kill-word",
        (Code::Backspace, ALT) => "backward-kill-word",
        (Code::Char('w'), CTRL) => "unix-word-rubout",
        (Code::Char('u'), CTRL) => "unix-line-discard",
        (Code::Char('y'), CTRL) => "yank",
        (Code::Char('l'), CTRL) => "clear-screen",
        (Code::Char('k'), CTRL) | (Code::Up, 0) => "up",
        (Code::Char('p'), CTRL) => "up-match",
        (Code::Char('j'), CTRL) | (Code::Down, 0) => "down",
        (Code::Char('n'), CTRL) => "down-match",
        (Code::PageUp, 0) => "page-up",
        (Code::PageDown, 0) => "page-down",
        (Code::Tab, 0) => "toggle-down",
        (Code::BackTab, 0) => "toggle-up",
        (Code::Up, SHIFT) => "preview-up",
        (Code::Down, SHIFT) => "preview-down",
        _ => return None,
    };
    let base = match key.code {
        Code::Char(' ') => "space".into(),
        Code::Char(c) => c.to_string(),
        Code::Up => "up".into(),
        Code::Down => "down".into(),
        Code::Left => "left".into(),
        Code::Right => "right".into(),
        Code::Home => "home".into(),
        Code::End => "end".into(),
        Code::Delete => "delete".into(),
        Code::Backspace => "backspace".into(),
        Code::PageUp => "page-up".into(),
        Code::PageDown => "page-down".into(),
        Code::Tab => "tab".into(),
        Code::BackTab => "shift-tab".into(),
        _ => return None,
    };
    let held = match key.mods {
        CTRL => "ctrl-",
        ALT => "alt-",
        SHIFT => "shift-",
        _ => "",
    };
    Some((action, format!("{held}{base}")))
}

/// Field index expressions as they are written.
fn written(fields: &[Field]) -> String {
    let number = |n: i64| if n == 0 { String::new() } else { n.to_string() };
    let one = |f: &Field| if f.begin == f.end && f.begin != 0 { number(f.begin) } else { format!("{}..{}", number(f.begin), number(f.end)) };
    fields.iter().map(one).collect::<Vec<_>>().join(",")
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
        ui.redraw_preview();
        Ok(())
    }

    fn paint(&mut self, ui: &mut Ui, out: &mut Vec<u8>) -> io::Result<()> {
        ui.refresh_preview(self.top);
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
    // something came that is not on the screen yet
    let mut stale = false;
    loop {
        let news = ui.take(feed)?;
        let results = ui.receive_all();
        let previewed = ui.receive_preview();
        ui.search();
        stale |= news || results || previewed;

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
                (urgent, stale) = (false, false);
            } else if stale {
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

/// The program that runs commands, with its arguments: `--with-shell`, or the shell of the user.
fn shell(opts: &Opts) -> Vec<String> {
    let given: Vec<String> = opts.with_shell.iter().flat_map(|s| s.split_whitespace()).map(str::to_string).collect();
    if !given.is_empty() {
        return given;
    }
    vec![std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "sh".into()), "-c".into()]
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
    let preview = match opts.preview {
        Some(_) => Some(Preview::new(Runner::start(shell(&opts), waker.try_clone().map_err(no_terminal)?))),
        None => None,
    };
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
        preview,
        changes: 0,
        previewing: None,
        windowed: false,
        done: ("start", String::new()),
        typed_at: Instant::now(),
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
