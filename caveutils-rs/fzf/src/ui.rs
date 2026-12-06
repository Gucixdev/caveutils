//! The interface: what is typed, what is chosen, and the loop that waits for the terminal, the input and the search.
//! The picture is made in `draw`. Ported from `fzf/ui.c` and `fzf/act.c`.

mod act;

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::ansi;
use crate::bind::{Action, Event, Keymap, Trigger};
use crate::draw::{self, ListArea};
use crate::items::{self, Chunk, Feed};
use crate::keys::{self, Code, Input, Key};
use crate::matcher::{Matcher, Matches};
use crate::opts::{Field, Layout, Opts};
use crate::pattern::Pattern;
use crate::placeholder::{self, Item, Source, Wants};
use crate::preview::{self, Preview};
use crate::runner::{Job, Runner};
use crate::screen::Screen;
use crate::term::{self, Tty, Waker};
use crate::theme::{self, Theme};
use crate::width::text_width;
use crate::window::{Placed, PreviewWindow, Rect};

/// A search that is done within this time after typing is drawn together with what was typed.
const SOON: Duration = Duration::from_millis(8);
/// No more than one picture in this time for input and results that arrive on their own.
const FRAME: Duration = Duration::from_millis(16);
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// A `wait` that holds longer than this is told of in the counts.
const PATIENCE: Duration = Duration::from_millis(200);

/// A search that was asked for.
struct Asked {
    query: Vec<u8>,
    chunks: usize,
    /// More input was to come.
    reading: bool,
    id: u64,
}

/// What `wait` holds back until the search is done.
struct Wait {
    since: Instant,
    pending: Vec<Action>,
}

/// The input of a `reload` that has not taken the place of the old one yet.
#[derive(Default)]
struct Pending {
    /// `reload-sync`: not before all of it is there.
    sync: bool,
    chunks: Vec<Arc<Chunk>>,
    headers: Vec<Vec<u8>>,
    done: bool,
    failed: bool,
}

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
    asked: Option<Asked>,
    searching: bool,
    /// The query of `search(...)`, which searches in place of what is typed until that changes.
    sought: Option<Vec<u8>>,
    /// `--disabled`, `disable-search`: what is typed does not search.
    pub paused: bool,
    /// The query that searched last; it stays while what is typed does not search.
    looked: Vec<u8>,
    /// Something besides the query and the input changed what a search finds.
    dirty: bool,
    /// The line under the pointer and the first line shown, as places in the results.
    pub current: usize,
    pub top: usize,
    /// The chosen lines by their number, with the order they were chosen in.
    pub selected: HashMap<usize, u64>,
    choices: u64,
    pub screen: Screen,
    pub list: ListArea,
    /// The rows each item shown takes, from the first one shown, where they are more than one.
    pub lines: Vec<usize>,
    /// How long items are shown now.
    pub wrap: crate::opts::Wrap,
    /// The columns of the first row of a wrapped item and of the others, as drawn last.
    pub wrap_caps: (usize, usize),
    /// After raw mode was switched: the line the pointer goes back to when the new list comes, and its row on the screen.
    pub focus: Option<(usize, usize, bool)>,
    /// The row of the prompt in the picture there is.
    pub prompt_row: Option<usize>,
    /// The column the input window starts at, among those of the finder.
    pub prompt_x: usize,
    clicked: Option<(usize, Instant)>,
    pub started: Instant,
    pub preview: Option<Preview>,
    /// How often what is chosen has changed.
    changes: u64,
    /// What the preview was last run for: the line, the changes, and the query where the command asks for it.
    previewing: Option<(Option<(u64, usize)>, u64, Vec<u8>)>,
    /// There was room for the preview.
    windowed: bool,
    /// The names of what was done last and of the key that did it, and when something was typed.
    done: (String, String),
    typed_at: Instant,
    /// The bindings as they are now: `unbind` and its relatives change them.
    keymap: Keymap,
    /// What has happened and is bound to something, to be acted on.
    events: VecDeque<Event>,
    wait: Option<Wait>,
    /// What `trigger(...)` is in the middle of doing.
    triggering: Vec<Trigger>,
    /// A key tried to go back from the start of the query.
    at_start: bool,
    pasting: bool,
    /// The line `focus` was last told of: which input it is of and its number.
    focused: Option<(u64, usize)>,
    /// Counts the inputs: every `reload` brings another one.
    revision: u64,
    /// The lines of `print(...)`.
    printed: Vec<String>,
    shell: Vec<String>,
    waker: Waker,
    feed: Receiver<Feed>,
    running: Option<items::Reload>,
    pending: Option<Pending>,
    /// The command of the last `reload`, and whether it failed.
    reloaded: String,
    /// The queries of earlier runs, with `--history`.
    history: Option<crate::history::History>,
    failed: bool,
    /// `--preview-window` as it was given: `change-preview-window` starts from it.
    initial_window: PreviewWindow,
}

enum Outcome {
    /// With the name of the `--expect` key that did it.
    Accept(Option<String>),
    /// `print-query`.
    Query,
    Abort,
    /// A command that takes the place of this program.
    Become(Box<Command>),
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

    /// The query that is to search now.
    fn effective(&self) -> Vec<u8> {
        match &self.sought {
            Some(query) => query.clone(),
            None if self.paused => self.looked.clone(),
            None => self.query_bytes(),
        }
    }

    /// Asks for a search when the query changed, or when there is new input and no search is under way.
    fn search(&mut self) {
        let query = self.effective();
        let chunks = self.chunks.len();
        let wanted = match &self.asked {
            None => true,
            Some(a) => self.dirty || a.query != query || (!self.searching && (a.chunks != chunks || a.reading != self.reading)),
        };
        if wanted {
            let id = self.matcher.search(&query, &self.chunks);
            self.looked.clone_from(&query);
            self.asked = Some(Asked { query, chunks, reading: self.reading, id });
            (self.searching, self.dirty) = (true, false);
        }
    }

    /// Whether the results are not yet those of all the input and of the query as it is: what `wait` waits for.
    fn unsettled(&self) -> bool {
        let query = self.effective();
        self.reading
            || self.searching
            || self.dirty
            || self.asked.as_ref().is_none_or(|a| a.query != query || a.reading || a.chunks != self.chunks.len())
    }

    fn receive(&mut self, matches: Matches) {
        let Some(asked) = &self.asked else { return };
        if matches.id != asked.id {
            return;
        }
        let reading = asked.reading;
        // the pointer stays at its place in the results, whatever is there now
        self.searching = matches.chunks() < asked.chunks;
        self.matches = matches;
        self.current = self.current.min(self.matches.len().saturating_sub(1));
        if let Some((id, row, raw)) = self.focus.filter(|f| f.2 == self.matches.is_raw()) {
            self.focus = None;
            if let Some(place) = self.matches.place_of(id) {
                self.current = place;
                self.top = place.saturating_sub(row);
            }
            let _ = raw;
        }
        if !self.searching && !reading {
            match self.matches.found {
                0 => self.happened(Event::Zero),
                1 => self.happened(Event::One),
                _ => {}
            }
            self.happened(Event::Result);
            self.happened(Event::ResultFinal);
        } else if self.reading && self.total > 0 {
            self.happened(Event::Result);
        }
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

    /// Takes in what has been read.
    fn take(&mut self) -> Result<bool, String> {
        let mut any = false;
        while let Ok(message) = self.feed.try_recv() {
            any = true;
            if let Some(pending) = &mut self.pending {
                match message {
                    Feed::Header(line) => pending.headers.push(line),
                    Feed::Chunk(chunk) => pending.chunks.push(chunk),
                    Feed::Failed => pending.failed = true,
                    Feed::Done(Some(error)) => return Err(error),
                    Feed::Done(None) => pending.done = true,
                }
                if pending.done || (!pending.sync && !(pending.headers.is_empty() && pending.chunks.is_empty())) {
                    self.replace_input();
                }
                continue;
            }
            match message {
                Feed::Header(line) => self.headers.push(line),
                Feed::Chunk(chunk) => {
                    self.total += chunk.len();
                    self.chunks.push(chunk);
                }
                Feed::Failed => self.failed = true,
                Feed::Done(Some(error)) => return Err(error),
                Feed::Done(None) => {
                    self.reading = false;
                    self.happened(Event::Load);
                }
            }
        }
        Ok(any)
    }

    /// Puts the input of a `reload` in the place of the one there was.
    fn replace_input(&mut self) {
        let Some(pending) = self.pending.take() else { return };
        self.total = pending.chunks.iter().map(|c| c.len()).sum();
        self.chunks = pending.chunks;
        self.headers = pending.headers;
        self.selected.clear();
        self.changes += 1;
        self.revision += 1;
        self.matcher.new_input();
        // the results there are speak of lines that are gone
        self.matches = Matches::default();
        self.asked = None;
        self.forget_search();
        self.reading = !pending.done;
        self.failed = pending.failed;
        if pending.done {
            self.happened(Event::Load);
        }
        self.settle(None);
    }

    /// The lines changed: they are to be searched again, with no query if what is typed does not search.
    fn forget_search(&mut self) {
        self.dirty = true;
        if self.paused {
            self.looked.clear();
        }
    }

    /// The command of a `reload` that did not end well.
    pub fn failure(&self) -> Option<&str> {
        self.failed.then_some(&self.reloaded)
    }

    /// Whether a `wait` has been holding for long enough to be told of.
    pub fn waiting(&self) -> bool {
        self.wait.as_ref().is_some_and(|w| w.since.elapsed() >= PATIENCE)
    }

    /// Whether what is typed does not search.
    pub fn sorting(&self) -> bool {
        self.matcher.sorts()
    }

    /* ----------------------------------------------------------------------------------------------------- editing */

    fn insert(&mut self, text: impl IntoIterator<Item = char>) {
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

    /* -------------------------------------------------------------------------------------------------------- list */

    /// Moves the pointer by so many places in the results. With `--cycle` it goes round from either end.
    fn step(&mut self, by: isize, cycle: bool) {
        let n = self.matches.len();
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

    /// Whether an item may take more than one row: wrapped, or with newlines in the items.
    pub fn spans(&self) -> bool {
        self.wrap != crate::opts::Wrap::Off || (self.opts.read0 && self.opts.multi_line) || self.opts.gap > 0
    }

    /// Up on the screen, which in the default layout is towards the worse matches.
    fn up(&mut self, by: isize, cycle: bool) {
        self.step(if self.opts.layout == Layout::Default { by } else { -by }, cycle);
    }

    fn page(&self) -> isize {
        self.list.rows.saturating_sub(1).max(1) as isize
    }

    /// Chooses a line; false when as many are chosen as may be.
    fn select(&mut self, id: usize) -> bool {
        if self.selected.contains_key(&id) {
            return true;
        }
        if self.selected.len() >= self.opts.multi {
            return false;
        }
        self.choices += 1;
        self.changes += 1;
        self.selected.insert(id, self.choices);
        true
    }

    fn deselect(&mut self, id: usize) {
        if self.selected.remove(&id).is_some() {
            self.changes += 1;
        }
    }

    /// Chooses the line under the pointer, or not any more; false when neither could be done.
    fn toggle(&mut self) -> bool {
        let Some((id, _)) = self.matches.get(self.current) else { return false };
        if self.selected.contains_key(&id) {
            self.deselect(id);
            true
        } else {
            self.select(id)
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

    /// Takes in what the command of the preview has written.
    fn receive_preview(&mut self) -> bool {
        self.with_preview(|preview, placed, opts, theme| preview.receive(placed, opts, theme)).unwrap_or(false)
    }

    fn redraw_preview(&mut self) {
        self.with_preview(|preview, placed, opts, theme| preview.resized(placed, opts, theme));
    }

    /// What the preview of a command is about: it runs again when this changes.
    fn preview_state(&mut self, template: &str) -> (Option<(u64, usize)>, u64, Vec<u8>) {
        let query = if placeholder::wants(template).query { self.query_bytes() } else { Vec::new() };
        (self.focus(), self.changes, query)
    }

    /// Runs the command of the preview again when what it is about has changed. `top` is the terminal row of the first
    /// row of the interface.
    fn refresh_preview(&mut self, top: usize) {
        let opts = self.opts.clone();
        let (Some(template), true) = (&opts.preview, self.preview.is_some()) else { return };
        // not before the results of what is in the query are there
        if self.matches.id == 0 || self.matches.query != self.effective() {
            return;
        }
        let (_, placed) = draw::areas(&opts, self.screen.width, self.screen.height);
        let appeared = placed.is_some() && !self.windowed;
        self.windowed = placed.is_some();
        // a window of no size still runs its command, a hidden one does not
        if placed.is_none() && (opts.preview_window.hidden || opts.preview_window.size > 0) {
            return;
        }
        // a window that is there for `preview(...)` alone has no command of its own
        if template.is_empty() {
            return;
        }
        let state = self.preview_state(template);
        if !appeared && self.previewing.as_ref() == Some(&state) {
            return;
        }
        self.previewing = Some(state);
        let job = self.preview_job(template, placed.as_ref(), top);
        if let Some(preview) = &self.preview {
            preview.run(job);
        }
    }

    /// The command of the preview with its placeholders filled in.
    fn preview_job(&mut self, template: &str, placed: Option<&Placed>, top: usize) -> Option<Job> {
        self.fill_in(template, false, true, placed, top)
    }

    /// A command for an action, with its placeholders filled in.
    fn job(&mut self, template: &str, force_plus: bool, required: bool, top: usize) -> Option<Job> {
        self.fill_in(template, force_plus, required, None, top)
    }

    /// With `required` there is no command when the placeholders ask for a line and there is none.
    fn fill_in(&mut self, template: &str, force_plus: bool, required: bool, placed: Option<&Placed>, top: usize) -> Option<Job> {
        let opts = self.opts.clone();
        let wants: Wants = placeholder::wants(template);
        let chosen = self.chosen();
        let focus = self.matches.get(self.current).map(|(id, _)| id);
        let plus = wants.selected || force_plus;
        // the placeholders ask for a line and there is none
        let nothing = wants.places && !wants.query && !wants.matched && !(plus && !chosen.is_empty()) && focus.is_none();
        if required && nothing {
            return None;
        }
        let found = if wants.matched { self.matches.found } else { 0 };
        let matched: Vec<usize> = (0..found).filter_map(|at| self.matches.matched(at).map(|(id, _)| id)).collect();
        let item = |id: usize| Item { index: Some(opts.header_lines + id), line: self.line(id) };
        let current = [focus.map(item).unwrap_or_default()];
        let mut selected: Vec<Item> = chosen.into_iter().map(item).collect();
        if selected.is_empty() {
            selected.push(current[0]);
        }
        let matched: Vec<Item> = matched.into_iter().map(item).collect();
        let query: String = self.query.iter().collect();
        let offset = preview::start_line(placed, &opts, &current);
        // `execute-multi` gives all the chosen lines to `{}` too
        let here: &[Item] = if force_plus { &selected } else { &current };
        // what is captured is run all the same, with nothing in the places
        let (here, selected): (&[Item], &[Item]) = if nothing { (&[], &[]) } else { (here, &selected) };
        let source = Source { query: &query, prompt: &opts.prompt, action: &self.done.0, current: here, selected, matched: &matched };
        let (command, files) = placeholder::expand(&opts, template, &source);
        let env = self.environment(focus, placed, top);
        Some(Job { command, files, env, offset })
    }

    /// The `FZF_*` variables commands get.
    fn environment(&self, focus: Option<usize>, placed: Option<&Placed>, top: usize) -> Vec<(&'static str, OsString)> {
        let o = &self.opts;
        let idle = self.typed_at.elapsed();
        let pointer = o.pointer.clone().unwrap_or_else(|| if o.unicode { "▌" } else { ">" }.into());
        let mut env: Vec<(&'static str, OsString)> = Vec::new();
        let mut set = |name: &'static str, value: String| env.push((name, value.into()));
        set("FZF_QUERY", self.query.iter().collect());
        set("FZF_ACTION", self.done.0.clone());
        set("FZF_KEY", self.done.1.clone());
        set("FZF_IDLE_TIME", idle.as_secs().to_string());
        set("FZF_IDLE_TIME_MS", idle.as_millis().to_string());
        set("FZF_PROMPT", o.prompt.clone());
        set("FZF_GHOST", o.ghost.clone());
        set("FZF_POINTER", pointer);
        for name in ["FZF_PREVIEW_LABEL", "FZF_BORDER_LABEL", "FZF_LIST_LABEL", "FZF_INPUT_LABEL", "FZF_HEADER_LABEL"] {
            set(name, String::new());
        }
        match self.wrap {
            crate::opts::Wrap::Off => {}
            crate::opts::Wrap::Char => set("FZF_WRAP", "char".into()),
            crate::opts::Wrap::Word => set("FZF_WRAP", "word".into()),
        }
        set("FZF_DIRECTION", if o.layout == Layout::Default { "up" } else { "down" }.into());
        for (name, fields) in [("FZF_NTH", &o.nth), ("FZF_WITH_NTH", &o.with_nth)] {
            if !fields.is_empty() {
                set(name, written(fields));
            }
        }
        set("FZF_INPUT_STATE", if o.no_input { "hidden" } else if self.paused { "disabled" } else { "enabled" }.into());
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

    /* ------------------------------------------------------------------------------------------------------- mouse */

    /// A button or the wheel: what it hits decides which of its bindings is done.
    fn mouse(&mut self, key: Key, column: usize, row: usize, window: &mut Window) -> Option<Outcome> {
        let opts = self.opts.clone();
        let (list, placed) = draw::areas(&opts, self.screen.width, self.screen.height);
        let on_list = list.holds(column, row);
        match key.code {
            Code::ScrollUp | Code::ScrollDown => {
                if on_list && self.matches.len() > 0 {
                    return self.key(key, window);
                }
                // with the scrollbar next to it
                if placed.is_some_and(|p| Rect { width: p.inner.width + 1, ..p.inner }.holds(column, row)) {
                    let code = if key.code == Code::ScrollUp { Code::PreviewScrollUp } else { Code::PreviewScrollDown };
                    return self.key(Key { code, mods: key.mods }, window);
                }
            }
            Code::Click | Code::RightClick if on_list => {
                if !self.opts.no_input && self.prompt_row == Some(row - list.y) {
                    let at = column.saturating_sub(list.x + self.prompt_x + text_width(&opts.prompt));
                    self.cursor = (at + self.query_off).min(self.query.len());
                    return None;
                }
                self.settle(None);
                let place = self.list.place(row - list.y, self.top, &self.lines).filter(|&p| p < self.matches.len())?;
                let moved = place != self.current;
                self.current = place;
                let double = key.code == Code::Click && self.clicked.is_some_and(|(r, when)| r == row && when.elapsed() < DOUBLE_CLICK);
                self.clicked = (key.code == Code::Click && !double).then(|| (row, Instant::now()));
                if double {
                    return self.key(Key { code: Code::DoubleClick, mods: 0 }, window);
                }
                let outcome = self.key(key, window);
                if moved && outcome.is_none() {
                    let now = self.focus();
                    if self.focused != now {
                        self.focused = now;
                        return self.event(Event::Focus, window);
                    }
                }
                return outcome;
            }
            _ => {}
        }
        None
    }

    fn handle(&mut self, input: Input, window: &mut Window) -> Option<Outcome> {
        if !matches!(input, Input::Cursor(..)) {
            self.typed_at = Instant::now();
        }
        match input {
            Input::Key(key) => self.key(key, window),
            Input::Mouse(key, column, row) => {
                let row = row.checked_sub(window.top)?;
                self.mouse(key, column, row, window)
            }
            // pasted text only fills the query, as in the C version; the original runs pasted control bytes as keys
            Input::Paste(bytes) => {
                if self.opts.no_input || self.wait.is_some() {
                    return None;
                }
                let text = String::from_utf8_lossy(&bytes);
                if let Some(last) = text.chars().last() {
                    self.done = ("bracketed-paste-end".into(), last.to_string());
                }
                let query = self.query.clone();
                self.insert(text.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).filter(|c| !c.is_control()));
                if self.query == query {
                    return None;
                }
                self.sought = None;
                // the pasted text changes the query once
                self.pasting = false;
                self.event(Event::Change, window)
            }
            Input::Cursor(..) => None,
        }
    }

    /* ------------------------------------------------------------------------------------------------------ output */

    /// What goes to standard output at the end. With `lines` the chosen lines, or else the current one, are among it;
    /// returns whether there was any.
    /// Keeps the query in the history file, as the original does when a line is accepted.
    fn remember(&mut self) -> io::Result<()> {
        let query: String = self.query.iter().collect();
        match &mut self.history {
            Some(history) => history.append(&query),
            None => Ok(()),
        }
    }

    fn print(&mut self, expected: Option<String>, lines: bool, out: &mut impl Write) -> io::Result<bool> {
        let opts = self.opts.clone();
        let end: &[u8] = if opts.print0 { b"\0" } else { b"\n" };
        let query = self.query_bytes();
        let pattern = Pattern::new(&opts, &query);
        let mut text = Vec::new();
        let mut line = |bytes: &[u8]| {
            text.extend_from_slice(bytes);
            text.extend_from_slice(end);
        };
        if opts.print_query || !lines {
            line(&query);
        }
        if lines {
            if !opts.expect.is_empty() {
                line(expected.unwrap_or_default().as_bytes());
            }
            self.printed.iter().for_each(|p| line(p.as_bytes()));
        }
        let mut chosen = if lines { self.chosen() } else { Vec::new() };
        if lines && chosen.is_empty() {
            chosen.extend(self.matches.get(self.current).map(|(id, _)| id));
        }
        for &id in &chosen {
            pattern.accepted(self.line(id), opts.header_lines + id, &mut text);
            text.extend_from_slice(end);
        }
        out.write_all(&text)?;
        out.flush()?;
        Ok(!chosen.is_empty())
    }
}

/// Field index expressions as they are written.
fn written(fields: &[Field]) -> String {
    let number = |n: i64| if n == 0 { String::new() } else { n.to_string() };
    let one = |f: &Field| if f.begin == f.end && f.begin != 0 { number(f.begin) } else { format!("{}..{}", number(f.begin), number(f.end)) };
    fields.iter().map(one).collect::<Vec<_>>().join(",")
}

/// What switches the terminal over and what undoes that. `beside`: the interface shares the screen.
fn modes(opts: &Opts, beside: bool) -> (Vec<u8>, Vec<u8>) {
    let (mut on, mut off) = (Vec::new(), Vec::new());
    let other = !beside && !std::env::var("TERM").is_ok_and(|t| t.starts_with("linux"));
    if other {
        on.extend_from_slice(b"\x1b[?1049h");
    }
    on.extend_from_slice(b"\x1b[?7l\x1b[?2004h");
    if opts.mouse {
        on.extend_from_slice(b"\x1b[?1000h\x1b[?1006h");
        off.extend_from_slice(b"\x1b[?1006l\x1b[?1000l");
    }
    off.extend_from_slice(b"\x1b[?2004l\x1b[?7h\x1b[?25h\x1b[0m");
    if other {
        off.extend_from_slice(b"\x1b[?1049l");
    }
    (on, off)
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
        let height = match ui.opts.height {
            None => rows,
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
        let (switch, undo) = modes(&ui.opts, ui.opts.height.is_some());
        on.extend(switch);
        self.tty.switch(&on, &undo)?;
        ui.screen.resize(columns, height);
        self.shown = true;
        Ok(())
    }

    /// Hands the terminal over to `f` and takes it back.
    fn lend(&mut self, ui: &mut Ui, f: impl FnOnce(&Tty) -> io::Result<()>) -> io::Result<()> {
        let beside = ui.opts.height.is_some();
        self.tty.restore();
        if beside && self.shown {
            // what is run gets a screen of its own
            self.tty.send(b"\x1b[?1049h\x1b[H")?;
        }
        term::lend(true);
        let ran = f(&self.tty);
        term::lend(false);
        if beside && self.shown {
            self.tty.send(b"\x1b[?1049l")?;
        }
        self.tty.raw()?;
        if self.shown {
            let (on, off) = modes(&ui.opts, beside);
            self.tty.switch(&on, &off)?;
            ui.screen.forget();
            ui.redraw_preview();
        }
        ran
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

fn session(ui: &mut Ui, window: &mut Window) -> Result<Outcome, String> {
    let lost = |e: io::Error| format!("the terminal failed: {e}");
    let opts = ui.opts.clone();
    // not to be drawn before the input is read and searched
    let mut holding = opts.select_1 || opts.exit_0 || opts.sync;
    let fitting = opts.height.is_some_and(|h| h.fit);
    let mut painted: Option<Instant> = None;
    let mut out = Vec::new();
    // whether the last wait ended with something typed or escape bytes ran out of patience
    let mut urgent = true;
    let mut partial_since: Option<Instant> = None;
    // something came that is not on the screen yet
    let mut stale = false;
    loop {
        let news = ui.take()?;
        let results = ui.receive_all();
        let previewed = ui.receive_preview();
        ui.search();
        stale |= news || results || previewed;

        if holding && !ui.reading {
            ui.settle(None);
            if opts.select_1 && ui.matches.found == 1 {
                if let Some(at) = (0..ui.matches.len()).find(|&at| ui.matches.hit(at)) {
                    ui.current = at;
                }
                return Ok(Outcome::Accept(None));
            }
            if opts.exit_0 && ui.matches.found == 0 {
                // nothing matched, and the lines that did not are not an answer
                ui.current = ui.matches.len();
                return Ok(Outcome::Accept(None));
            }
            holding = false;
            urgent = true;
        }

        let ready = !holding && !(fitting && !window.shown && ui.reading && ui.started.elapsed() < Duration::from_secs(1));
        if ready && !window.shown {
            ui.settle(Some(SOON));
            window.open(ui).map_err(lost)?;
        }

        // what has happened; what that brings about waits for the next round
        if window.shown {
            for _ in 0..ui.events.len() {
                let Some(event) = ui.events.pop_front() else { break };
                if let Some(outcome) = ui.event(event, window) {
                    return Ok(outcome);
                }
                (urgent, stale) = (true, true);
            }
            let held = ui.wait.is_some();
            if let Some(outcome) = ui.go_on(window) {
                return Ok(outcome);
            }
            urgent |= held && ui.wait.is_none();
        }

        // what was typed; before the first picture only while that is far off
        let mut typed = false;
        loop {
            let flush = partial_since.is_some_and(|s| s.elapsed() >= Duration::from_millis(keys::patience_ms(&window.typed)));
            let Some((used, input)) = keys::decode(&window.typed, flush) else { break };
            window.typed.drain(..used);
            partial_since = None;
            if let Some(input) = input {
                typed = true;
                let held = ui.wait.is_some();
                ui.pasting = matches!(input, Input::Paste(_));
                if let Some(outcome) = ui.handle(input, window) {
                    return Ok(outcome);
                }
                // a search that is quickly done does not leave what follows to be thrown away
                if !held && ui.wait.is_some() {
                    ui.settle(Some(SOON));
                    if let Some(outcome) = ui.go_on(window) {
                        return Ok(outcome);
                    }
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
            ui.happened(Event::Resize);
            urgent = true;
        }

        // the picture
        let mut timeout = None;
        if ready {
            let due = typed || urgent || painted.is_none_or(|p| p.elapsed() >= FRAME);
            if due {
                window.paint(ui, &mut out).map_err(lost)?;
                painted = Some(Instant::now());
                (urgent, stale) = (false, false);
                let now = ui.focus();
                if now != ui.focused {
                    ui.focused = now;
                    ui.happened(Event::Focus);
                }
            } else if stale {
                timeout = painted.map(|p| FRAME.saturating_sub(p.elapsed()));
            }
            if ui.reading {
                // the spinner turns
                timeout = Some(timeout.unwrap_or(Duration::from_millis(100)));
            }
            if ui.wait.is_some() && !ui.waiting() {
                timeout = Some(timeout.map_or(PATIENCE, |t| t.min(PATIENCE)));
                stale = true;
            }
        } else if fitting && !holding {
            timeout = Some(Duration::from_millis(50));
        }
        if !window.typed.is_empty() {
            timeout = Some(Duration::from_millis(keys::patience_ms(&window.typed)));
        }
        if window.shown && !ui.events.is_empty() {
            timeout = Some(Duration::ZERO);
        }
        // whatever arrived while this was going on has left a wake-up behind
        window.tty.wait(timeout, &mut window.typed).map_err(lost)?;
    }
}

/// The program that runs commands, with its arguments: `--with-shell`, or the shell of the user.
pub fn shell(opts: &Opts) -> Vec<String> {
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
    if let Some(name) = opts.unported_binding() {
        return Err(format!("--bind: {name} is not ported yet"));
    }
    let opts = Arc::new(opts);
    let theme = theme_of(&opts)?;
    let no_terminal = |e: io::Error| format!("cannot use the terminal: {e}");
    let (mut tty, waker) = Tty::open().map_err(no_terminal)?;
    tty.raw().map_err(no_terminal)?;
    let (to, feed) = mpsc::channel();
    let another = || waker.try_clone().map_err(no_terminal);
    let matcher = Matcher::start(opts.clone(), another()?);
    let shell = shell(&opts);
    let preview = match opts.preview {
        Some(_) => Some(Preview::new(Runner::start(shell.clone(), another()?))),
        None => None,
    };
    if opts.start_reload.is_none() {
        items::start(if opts.read0 { 0 } else { b'\n' }, opts.header_lines, opts.walker.clone(), to, another()?);
    }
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
        sought: None,
        paused: opts.disabled,
        looked: Vec::new(),
        dirty: false,
        current: 0,
        top: 0,
        selected: HashMap::new(),
        choices: 0,
        screen: Screen::default(),
        list: ListArea::default(),
        lines: Vec::new(),
        wrap: opts.wrap,
        wrap_caps: (0, 0),
        focus: None,
        prompt_row: None,
        prompt_x: 0,
        clicked: None,
        started: Instant::now(),
        preview,
        changes: 0,
        previewing: None,
        windowed: false,
        done: ("start".into(), String::new()),
        typed_at: Instant::now(),
        keymap: opts.keymap.clone(),
        events: VecDeque::new(),
        wait: None,
        triggering: Vec::new(),
        at_start: false,
        pasting: false,
        focused: None,
        revision: 0,
        printed: Vec::new(),
        shell,
        waker,
        feed,
        running: None,
        pending: None,
        reloaded: String::new(),
        history: match &opts.history {
            Some(path) => Some(crate::history::History::open(path, opts.history_size)?),
            None => None,
        },
        failed: false,
        initial_window: opts.preview_window.clone(),
        opts: opts.clone(),
    };
    if let Some((template, sync)) = &opts.start_reload {
        // the input is what this command writes
        let job = ui.job(template, false, false, 0);
        if let Some(job) = job {
            ui.reload(job, *sync);
        }
    }
    ui.happened(Event::Start);
    let mut window = Window { tty, top: 0, shown: false, typed: Vec::new() };
    let outcome = session(&mut ui, &mut window);
    let closed = window.close(&ui);
    let outcome = outcome?;
    closed.map_err(|e| format!("the terminal failed: {e}"))?;
    let written = match outcome {
        Outcome::Abort => return Ok(ExitCode::from(130)),
        Outcome::Become(mut command) => {
            // the threads of the preview and of a reload end their commands before this process is another
            drop(ui);
            if !io::IsTerminal::is_terminal(&io::stdin()) {
                command.stdin(window.tty.handle().map_err(no_terminal)?);
            }
            let error = command.exec();
            return Err(format!("become: {error}"));
        }
        Outcome::Query => ui.remember().and_then(|_| ui.print(None, false, &mut io::stdout().lock()).map(|_| true)),
        Outcome::Accept(expected) => ui.remember().and_then(|_| ui.print(expected, true, &mut io::stdout().lock())),
    };
    match written {
        Ok(any) => Ok(ExitCode::from(if any { 0 } else { 1 })),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
        Err(e) => Err(format!("cannot write: {e}")),
    }
}
