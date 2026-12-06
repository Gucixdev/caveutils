//! What keys and events do: the actions of `--bind`, run in order, the way `terminal.go` of fzf 0.75.0 runs them.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Instant;

use crate::bind::{self, Action, Event, Kind, Trigger};
use crate::draw;
use crate::items;
use crate::keys::{Key, Code};
use crate::opts::{Layout, Opts};
use crate::pattern::Pattern;
use crate::preview::{self, Preview};
use crate::runner::{Job, Runner};
use crate::width::text_width;
use crate::window::PreviewWindow;

use super::{Outcome, Pending, Ui, Wait, Window};

/// No more than so many lists of `focus` follow one another.
const FOCUSES: usize = 10_000;

/// Whether an action looks at the results: those of what has been typed are waited for before the keys that lead to it.
fn on_results(kind: Kind) -> bool {
    use Kind::*;
    matches!(
        kind,
        Accept | AcceptNonEmpty | AcceptOrPrintQuery | Up | Down | UpMatch | DownMatch | PageUp | PageDown | HalfPageUp
            | HalfPageDown | OffsetUp | OffsetDown | OffsetMiddle | First | Last | Best | Position | Toggle | ToggleUp
            | ToggleDown | ToggleIn | ToggleOut | ToggleAll | SelectAll | DeselectAll | Select | Deselect | ReplaceQuery
            | Exclude | ExcludeMulti | PrevSelected | NextSelected | Execute | ExecuteMulti | ExecuteSilent | Become
            | Transform | Reload | ReloadSync | Preview
    )
}

/// Whether an action is one that runs something: such are not what `$FZF_ACTION` tells of.
fn runs(kind: Kind) -> bool {
    use Kind::*;
    matches!(
        kind,
        Transform | TransformGhost | TransformHeader | TransformFooter | TransformPointer | TransformPrompt | TransformQuery
            | TransformBorderLabel | TransformListLabel | TransformInputLabel | TransformHeaderLabel | TransformFooterLabel
            | TransformPreviewLabel | TransformSearch | Preview | ChangePreview | RefreshPreview | Execute | ExecuteSilent | ExecuteMulti | Reload
            | ReloadSync | Become
    )
}

fn letter_or_number(c: char) -> bool {
    c.is_alphanumeric()
}

/// Where a word to the left of `cursor` starts: after the last place at which a word begins.
fn word_back(text: &[char], begins: impl Fn(char, char) -> bool) -> usize {
    (0..text.len().saturating_sub(1)).rev().find(|&i| begins(text[i], text[i + 1])).map_or(0, |i| i + 1)
}

/// How far to the right the word at the start of `text` ends; the end of the text ends it too.
fn word_forward(text: &[char], ends: impl Fn(char, char) -> bool) -> usize {
    match (0..text.len().saturating_sub(1)).find(|&i| ends(text[i], text[i + 1])) {
        Some(i) => i + 1,
        None => text.len(),
    }
}

fn camel(a: char, b: char) -> bool {
    a.is_ascii_lowercase() && b.is_ascii_uppercase()
}

fn word_begins(a: char, b: char) -> bool {
    !letter_or_number(a) && letter_or_number(b)
}

fn word_ends(a: char, b: char) -> bool {
    letter_or_number(a) && !letter_or_number(b)
}

fn trimmed(mut text: &[u8]) -> &[u8] {
    while let [rest @ .., b'\r' | b'\n'] = text {
        text = rest;
    }
    text
}

impl Ui {
    /* ------------------------------------------------------------------------------------------------ the triggers */

    /// A key: `--expect` first, then what is bound to it, then, for a character, typing it.
    pub(super) fn key(&mut self, key: Key, window: &mut Window) -> Option<Outcome> {
        if self.wait.is_none() {
            if let Some((_, name)) = self.opts.expect.iter().find(|(k, _)| *k == key) {
                let name = name.clone();
                self.settle(None);
                return Some(Outcome::Accept(Some(name)));
            }
        }
        self.done.1 = bind::key_name(key);
        let list = match self.keymap.get(&Trigger::Key(key)) {
            Some(list) => list.clone(),
            None => match key {
                Key { code: Code::Char(c), mods: 0 } if !c.is_control() => {
                    return self.around(window, |ui, _| {
                        if ui.wait.is_none() {
                            let query = ui.query.clone();
                            ui.insert([c]);
                            ui.finish(Kind::Char, query);
                        }
                        None
                    });
                }
                _ => Vec::new(),
            },
        };
        self.perform(list, window)
    }

    /// An event that has happened, if something is bound to it.
    pub(super) fn event(&mut self, event: Event, window: &mut Window) -> Option<Outcome> {
        let list = self.keymap.get(&Trigger::Event(event))?.clone();
        self.perform(list, window)
    }

    /// Remembers that something happened; it is acted on when the loop comes to it.
    pub(super) fn happened(&mut self, event: Event) {
        if self.keymap.contains_key(&Trigger::Event(event)) {
            self.events.push_back(event);
        }
    }

    /// Runs a list of actions as one stroke.
    pub(super) fn perform(&mut self, list: Vec<Action>, window: &mut Window) -> Option<Outcome> {
        if list.iter().any(|a| on_results(a.kind)) {
            self.settle(None);
        }
        self.around(window, |ui, window| ui.actions(list, window))
    }

    /// What goes around a stroke: `change`, `backward-eof` and `multi` follow from what it did.
    pub(super) fn around(&mut self, window: &mut Window, stroke: impl FnOnce(&mut Ui, &mut Window) -> Option<Outcome>) -> Option<Outcome> {
        let (query, changes) = (self.query.clone(), self.changes);
        self.at_start = false;
        if let Some(outcome) = stroke(self, window) {
            return Some(outcome);
        }
        let changed = query != self.query && !self.pasting;
        let followers = [(changed, Event::Change), (self.at_start, Event::BackwardEof), (changes != self.changes, Event::Multi)];
        for (happened, event) in followers {
            if let (true, Some(list)) = (happened, self.keymap.get(&Trigger::Event(event))) {
                let list = list.clone();
                if let Some(outcome) = self.actions(list, window) {
                    return Some(outcome);
                }
            }
        }
        None
    }

    /// The line under the pointer, as `focus` tells lines apart: which input it is of and its number.
    pub(super) fn focus(&mut self) -> Option<(u64, usize)> {
        let revision = self.revision;
        self.matches.get(self.current).map(|(id, _)| (revision, id))
    }

    /// Runs the actions, and after them those of `focus` for as long as they move the pointer to another line.
    fn actions(&mut self, mut list: Vec<Action>, window: &mut Window) -> Option<Outcome> {
        let query = self.query.clone();
        for _ in 0..FOCUSES {
            let focus = self.focus();
            for (i, action) in list.iter().enumerate() {
                if action.kind == Kind::Wait {
                    if self.wait.is_some() {
                        return None;
                    }
                    if self.query != query || self.unsettled() {
                        self.wait = Some(Wait { since: Instant::now(), pending: list[i + 1..].to_vec() });
                        return None;
                    }
                    continue;
                }
                let blocked = self.wait.is_some();
                if let Some(outcome) = self.action(action, window) {
                    return Some(outcome);
                }
                if !blocked {
                    // what was run from inside the action may have started a wait
                    if let Some(wait) = &mut self.wait {
                        wait.pending.extend_from_slice(&list[i + 1..]);
                        return None;
                    }
                }
            }
            let now = self.focus();
            match self.keymap.get(&Trigger::Event(Event::Focus)) {
                Some(on_focus) if now != focus && self.wait.is_none() => {
                    list = on_focus.clone();
                    self.focused = now;
                }
                _ => break,
            }
        }
        None
    }

    /// Goes on with what `wait` held back, once the search it waited for is done.
    pub(super) fn go_on(&mut self, window: &mut Window) -> Option<Outcome> {
        if self.wait.is_none() || self.unsettled() {
            return None;
        }
        let pending = self.wait.take()?.pending;
        if pending.is_empty() {
            return None;
        }
        self.around(window, |ui, window| ui.actions(pending, window))
    }

    /// What every action that changed the query or not leaves behind.
    fn finish(&mut self, kind: Kind, query: Vec<char>) {
        if !runs(kind) {
            self.done.0 = kind.name();
        }
        if self.opts.no_input {
            self.cursor = query.len();
            self.query = query;
            self.at_start = false;
        } else if self.query != query {
            self.sought = None;
        }
    }

    /* ------------------------------------------------------------------------------------------------ one action */

    fn action(&mut self, action: &Action, window: &mut Window) -> Option<Outcome> {
        use Kind as K;
        let kind = action.kind;
        if self.wait.is_some() {
            if matches!(kind, K::Abort | K::Cancel) {
                self.wait = None;
            }
            return None;
        }
        let query = self.query.clone();
        let arg = &action.arg;
        match kind {
            K::Ignore | K::Click | K::Wait => {}
            K::Char => {
                if let Some(c) = self.done.1.chars().next() {
                    let c = if self.done.1 == "space" { ' ' } else { c };
                    self.insert([c]);
                }
            }
            K::Put => self.insert(arg.chars()),
            K::PrevHistory | K::NextHistory => {
                let now: String = self.query.iter().collect();
                if let Some(history) = &mut self.history {
                    history.override_current(&now);
                    let text = if kind == K::PrevHistory { history.previous() } else { history.next() };
                    self.set_query(&text);
                }
            }

            K::Abort => return Some(Outcome::Abort),
            K::Accept => return Some(self.accept()),
            K::AcceptNonEmpty => {
                if !self.selected.is_empty() || self.matches.len() > 0 || (!self.reading && self.total == 0) {
                    return Some(self.accept());
                }
            }
            K::AcceptOrPrintQuery => {
                if !self.selected.is_empty() || self.matches.len() > 0 {
                    return Some(self.accept());
                }
                return Some(Outcome::Query);
            }
            K::PrintQuery => return Some(Outcome::Query),
            K::Print => self.printed.push(arg.clone()),
            K::Close => {
                if self.window_shown() {
                    self.show_preview(false, window);
                } else {
                    return Some(Outcome::Abort);
                }
            }

            K::BeginningOfLine => self.cursor = 0,
            K::EndOfLine => self.cursor = self.query.len(),
            K::BackwardChar => self.cursor = self.cursor.saturating_sub(1),
            K::ForwardChar => self.cursor = (self.cursor + 1).min(self.query.len()),
            K::BackwardWord => self.cursor = self.back(word_begins),
            K::BackwardSubWord => self.cursor = self.back(|a, b| camel(a, b) || word_begins(a, b)),
            K::ForwardWord => self.cursor = self.forward(word_ends),
            K::ForwardSubWord => self.cursor = self.forward(|a, b| camel(a, b) || word_ends(a, b)),
            K::DeleteChar => {
                self.delete();
            }
            K::DeleteCharEof => {
                if !self.delete() && self.cursor == 0 {
                    return Some(Outcome::Abort);
                }
            }
            K::BackwardDeleteChar => {
                self.at_start |= self.query.is_empty();
                self.remove(self.cursor.saturating_sub(1), false);
            }
            K::BackwardDeleteCharEof => {
                if self.query.is_empty() {
                    return Some(Outcome::Abort);
                }
                self.remove(self.cursor.saturating_sub(1), false);
            }
            K::Cancel => {
                if self.query.is_empty() {
                    return Some(Outcome::Abort);
                }
                self.killed = std::mem::take(&mut self.query);
                self.cursor = 0;
            }
            K::ClearQuery => {
                self.query.clear();
                self.cursor = 0;
            }
            K::KillLine => self.remove(self.query.len(), true),
            K::UnixLineDiscard => {
                self.at_start |= self.query.is_empty();
                self.remove(0, true);
            }
            K::UnixWordRubout => self.rub_out(self.back(|a, b| a.is_whitespace() && !b.is_whitespace())),
            K::BackwardKillWord => self.rub_out(self.back(word_begins)),
            K::BackwardKillSubWord => self.rub_out(self.back(|a, b| camel(a, b) || word_begins(a, b))),
            K::KillWord => self.remove(self.forward(word_ends), true),
            K::KillSubWord => self.remove(self.forward(|a, b| camel(a, b) || word_ends(a, b)), true),
            K::Yank => self.insert(self.killed.clone()),
            K::ChangeQuery => self.set_query(arg),
            K::ReplaceQuery => {
                if let Some((_, line)) = self.matches.get(self.current) {
                    let text = String::from_utf8_lossy(line).into_owned();
                    let text = if self.opts.ansi { String::from_utf8_lossy(&crate::ansi::strip(text.as_bytes())).into_owned() } else { text };
                    self.set_query(&text);
                }
            }

            K::Up => self.up(1, true),
            K::Down => self.up(-1, true),
            K::UpMatch => self.up_match(1),
            K::DownMatch => self.up_match(-1),
            K::PageUp => self.paged(self.page(), 1),
            K::PageDown => self.paged(self.page(), -1),
            K::HalfPageUp => self.paged(self.half_page(), 1),
            K::HalfPageDown => self.paged(self.half_page(), -1),
            K::OffsetUp => self.offset(1),
            K::OffsetDown => self.offset(-1),
            K::OffsetMiddle => self.top = self.current.saturating_sub(self.list.rows.saturating_sub(1) / 2),
            K::First | K::Best => self.current = 0,
            K::Last => self.current = self.matches.len().saturating_sub(1),
            K::Position => {
                if let Ok(n) = arg.trim().parse::<i64>() {
                    let at = if n > 0 { n - 1 } else if n < 0 { n + self.matches.len() as i64 } else { 0 };
                    self.current = (at.max(0) as usize).min(self.matches.len().saturating_sub(1));
                }
            }
            K::PrevSelected | K::NextSelected => self.to_selected(kind == K::NextSelected),

            K::Toggle => {
                if self.opts.multi > 0 {
                    self.toggle();
                }
            }
            K::ToggleDown | K::ToggleUp | K::ToggleIn | K::ToggleOut => {
                // only the defaults have these as one action; `--bind` gives a toggle and a move
                let upwards = match kind {
                    K::ToggleDown => false,
                    K::ToggleUp => true,
                    K::ToggleIn => self.opts.layout != Layout::Default,
                    _ => self.opts.layout == Layout::Default,
                };
                if self.opts.multi > 0 && self.toggle() {
                    self.up(if upwards { 1 } else { -1 }, true);
                }
            }
            K::Select | K::Deselect => {
                if let (true, Some((id, _))) = (self.opts.multi > 0, self.matches.get(self.current)) {
                    if kind == K::Select {
                        self.select(id);
                    } else {
                        self.deselect(id);
                    }
                }
            }
            K::SelectAll | K::DeselectAll | K::ToggleAll => {
                if self.opts.multi > 0 {
                    self.all(kind);
                }
            }
            K::ClearSelection => {
                if self.opts.multi > 0 && !self.selected.is_empty() {
                    self.selected.clear();
                    self.changes += 1;
                }
            }
            K::ChangeMulti => {
                let most = if arg.is_empty() { Some(usize::MAX) } else { arg.parse().ok() };
                if let Some(most) = most {
                    if self.opts.multi > 0 && self.opts.multi != most && !self.selected.is_empty() {
                        self.selected.clear();
                        self.changes += 1;
                    }
                    self.change(|o| o.multi = most);
                }
            }
            K::Exclude | K::ExcludeMulti => self.exclude(kind == K::ExcludeMulti),

            K::ClearScreen => {
                self.screen.forget();
                self.redraw_preview();
            }
            K::Bell => {
                let _ = window.tty.send(b"\x07");
            }

            K::ChangePrompt => self.change(|o| o.prompt = arg.clone()),
            K::ChangeGhost => self.change(|o| o.ghost = arg.clone()),
            K::ChangePointer => self.change_pointer(arg),
            K::ChangeHeader => self.change(|o| o.header = text_of(arg.as_bytes())),
            K::ChangeFooter => self.change(|o| o.footer = text_of(arg.as_bytes())),
            K::ChangeBorderLabel | K::ChangeListLabel | K::ChangeInputLabel | K::ChangeHeaderLabel | K::ChangeFooterLabel
            | K::ChangePreviewLabel => self.set_label(kind, arg.clone()),
            K::TransformBorderLabel | K::TransformListLabel | K::TransformInputLabel | K::TransformHeaderLabel
            | K::TransformFooterLabel | K::TransformPreviewLabel => {
                let text = self.captured_line(arg, window);
                self.set_label(kind, text);
            }
            K::ShowHeader => self.change(|o| o.header_hidden = false),
            K::HideHeader => self.change(|o| o.header_hidden = true),
            K::ToggleHeader => self.change(|o| o.header_hidden = !o.header_hidden),
            K::ToggleHscroll => self.change(|o| o.hscroll = !o.hscroll),
            K::ShowInput => self.change(|o| o.no_input = false),
            K::HideInput => self.change(|o| o.no_input = true),
            K::ToggleInput => self.change(|o| o.no_input = !o.no_input),

            K::ToggleSort => {
                self.matcher.toggle_sort();
                self.dirty = true;
            }
            K::ToggleSearch => {
                self.paused = !self.paused;
                self.dirty |= !self.paused;
            }
            K::EnableSearch => {
                self.paused = false;
                self.dirty = true;
            }
            K::DisableSearch => self.paused = true,
            K::Search => self.sought = Some(arg.clone().into_bytes()),

            K::Unbind => self.rebind(arg, |ui, trigger| {
                ui.keymap.remove(&trigger);
            }),
            K::Rebind => self.rebind(arg, |ui, trigger| {
                if let Some(list) = ui.opts.keymap.get(&trigger) {
                    ui.keymap.insert(trigger, list.clone());
                }
            }),
            K::ToggleBind => self.rebind(arg, |ui, trigger| {
                if ui.keymap.remove(&trigger).is_none() {
                    if let Some(list) = ui.opts.keymap.get(&trigger) {
                        ui.keymap.insert(trigger, list.clone());
                    }
                }
            }),
            K::Trigger => {
                if let Some(outcome) = self.trigger(arg, window) {
                    return Some(outcome);
                }
            }

            K::Transform => {
                let body = self.captured(arg, window);
                if let Ok(list) = bind::actions(&String::from_utf8_lossy(trimmed(&body)), self.printable_key()) {
                    if let Some(outcome) = self.actions(list, window) {
                        return Some(outcome);
                    }
                }
            }
            K::TransformPrompt => {
                let text = self.captured_line(arg, window);
                self.change(|o| o.prompt = text);
            }
            K::TransformGhost => {
                let text = self.captured_line(arg, window);
                self.change(|o| o.ghost = text);
            }
            K::TransformPointer => {
                let text = self.captured_line(arg, window);
                self.change_pointer(&text);
            }
            K::TransformQuery => {
                let text = self.captured_line(arg, window);
                self.set_query(&text);
            }
            K::TransformSearch => {
                let text = self.captured_line(arg, window);
                self.sought = Some(text.into_bytes());
            }
            K::TransformHeader => {
                let body = self.captured(arg, window);
                self.change(|o| o.header = text_of(&body));
            }
            K::TransformFooter => {
                let body = self.captured(arg, window);
                self.change(|o| o.footer = text_of(&body));
            }

            K::Execute | K::ExecuteMulti => self.execute(arg, kind == K::ExecuteMulti, window),
            K::ExecuteSilent => {
                if let Some(job) = self.job(arg, false, true, window.top) {
                    let _ = self.command(&job).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
                    remove_files(&job);
                }
            }
            K::Become => {
                if let Some(job) = self.job(arg, false, true, window.top) {
                    return Some(Outcome::Become(Box::new(self.command(&job))));
                }
            }
            K::Reload | K::ReloadSync => {
                if let Some(job) = self.job(arg, false, true, window.top) {
                    self.reload(job, kind == K::ReloadSync);
                }
            }

            K::ShowPreview => self.show_preview(true, window),
            K::HidePreview => self.show_preview(false, window),
            K::TogglePreview => {
                let show = !self.window_shown();
                self.show_preview(show, window);
            }
            K::ToggleWrap | K::ToggleWrapWord => {
                use crate::opts::Wrap;
                // the word toggle: wrapping by word, or both off if it was already by word
                self.wrap = match (kind, self.wrap) {
                    (K::ToggleWrap, Wrap::Off) => Wrap::Char,
                    (K::ToggleWrap, _) => Wrap::Off,
                    (_, Wrap::Word) => Wrap::Off,
                    _ => Wrap::Word,
                };
            }
            K::ToggleRaw | K::EnableRaw | K::DisableRaw => {
                let on = match kind {
                    K::ToggleRaw => !self.matcher.raw(),
                    K::EnableRaw => true,
                    _ => false,
                };
                if on != self.matcher.raw() {
                    self.switch_raw(on);
                }
            }
            K::ToggleMultiLine => self.change(|o| o.multi_line = !o.multi_line),
            K::TogglePreviewWrap | K::TogglePreviewWrapWord => {
                if self.window_shown() {
                    self.change(|o| {
                        let w = &mut o.preview_window;
                        if kind == K::TogglePreviewWrapWord {
                            w.wrap_word = !w.wrap_word;
                            w.wrap = w.wrap_word;
                        } else {
                            w.wrap = !w.wrap;
                            w.wrap_word &= w.wrap;
                        }
                    });
                    self.redraw_preview();
                }
            }
            K::Preview => self.preview_once(arg, window),
            K::RefreshPreview => self.previewing = None,
            K::ChangePreview => {
                if self.opts.preview.as_deref() != Some(arg.as_str()) {
                    self.change(|o| o.preview = Some(arg.clone()));
                    self.relaid(window);
                }
            }
            K::ChangePreviewWindow => self.change_preview_window(arg, window),
            K::PreviewTop | K::PreviewBottom | K::PreviewUp | K::PreviewDown | K::PreviewPageUp | K::PreviewPageDown
            | K::PreviewHalfPageUp | K::PreviewHalfPageDown => self.scroll_by(kind),

            // refused before the interface starts; the ones the defaults bind do nothing
            _ => {}
        }
        self.finish(kind, query);
        None
    }

    /// Raw mode on or off. The pointer stays on its line, or when that is not a match, goes to the nearest one.
    fn switch_raw(&mut self, on: bool) {
        let row = self.current.saturating_sub(self.top);
        let at = (0..self.matches.len())
            .flat_map(|d| [self.current + d, self.current.wrapping_sub(d)])
            .filter(|&p| p < self.matches.len())
            .find(|&p| on || self.matches.hit(p));
        if let Some(id) = at.and_then(|p| self.matches.get(p).map(|(id, _)| id)) {
            self.focus = Some((id, row, on));
        }
        self.matcher.set_raw(on);
        self.dirty = true;
    }

    /// Up or down to the next line that matched; where raw mode lists the others, they are passed over.
    fn up_match(&mut self, by: isize) {
        if !self.matches.is_raw() {
            return self.up(by, true);
        }
        let (current, top) = (self.current, self.top);
        for _ in 0..self.matches.len() {
            let before = self.current;
            self.up(by, true);
            if self.current == before {
                break;
            }
            if self.matches.hit(self.current) {
                return;
            }
        }
        (self.current, self.top) = (current, top);
    }

    fn accept(&mut self) -> Outcome {
        self.settle(None);
        Outcome::Accept(None)
    }

    /// Changes an option while running.
    fn change(&mut self, how: impl FnOnce(&mut Opts)) {
        how(Arc::make_mut(&mut self.opts));
    }

    /// Sets the label of the border, of a section or of the preview window, whichever the action names.
    fn set_label(&mut self, kind: Kind, text: String) {
        use Kind::*;
        self.change(|o| match kind {
            ChangeBorderLabel | TransformBorderLabel => o.border_label = text,
            ChangeListLabel | TransformListLabel => o.labels[0].0 = text,
            ChangeInputLabel | TransformInputLabel => o.labels[1].0 = text,
            ChangeHeaderLabel | TransformHeaderLabel => o.labels[2].0 = text,
            ChangeFooterLabel | TransformFooterLabel => o.labels[3].0 = text,
            _ => o.preview_label.0 = text,
        });
    }

    /// Whether the key could be typed, which `put` without an argument needs.
    fn printable_key(&self) -> bool {
        self.done.1 == "space" || self.done.1.chars().count() == 1
    }

    /* --------------------------------------------------------------------------------------------------- the query */

    fn back(&self, begins: impl Fn(char, char) -> bool) -> usize {
        word_back(&self.query[..self.cursor], begins)
    }

    fn forward(&self, ends: impl Fn(char, char) -> bool) -> usize {
        self.cursor + word_forward(&self.query[self.cursor..], ends)
    }

    /// Takes out what is before the cursor from `to` on, as the word keys that go back do.
    fn rub_out(&mut self, to: usize) {
        self.at_start |= self.query.is_empty();
        if self.cursor > 0 {
            self.remove(to, true);
        }
    }

    /// Takes out the character under the cursor; false when there is none.
    fn delete(&mut self) -> bool {
        let there = self.cursor < self.query.len();
        if there {
            self.query.remove(self.cursor);
        }
        there
    }

    fn set_query(&mut self, text: &str) {
        self.query = text.chars().collect();
        self.cursor = self.query.len();
    }

    /* ---------------------------------------------------------------------------------------------------- the list */

    /// A page up (1) or down (-1) by so many rows. With wrapping the pointer goes item by item and stops before the list
    /// would be scrolled further than one screen of the items, as the original does it.
    fn paged(&mut self, rows_to_move: isize, dir: isize) {
        if !self.spans() {
            return self.up(dir * rows_to_move, false);
        }
        let rows = self.list.rows;
        let found = self.matches.len();
        if found == 0 || rows == 0 {
            return;
        }
        let opts = self.opts.clone();
        let pattern = Pattern::new(&opts, &self.matches.query);
        let direction = if self.opts.layout == Layout::Default { dir } else { -dir };
        let lines = |ui: &mut Ui, p: usize| draw::wrapped_height(ui, &pattern, p).min(rows);
        let (mut max_offset, mut min_offset, mut sum) = (self.top, self.top as isize, 0);
        if direction > 0 {
            while max_offset < found {
                sum += lines(self, max_offset);
                if sum >= rows {
                    break;
                }
                max_offset += 1;
            }
        } else {
            while min_offset >= 0 && (min_offset as usize) < found {
                sum += lines(self, min_offset as usize);
                if sum >= rows {
                    if sum > rows {
                        min_offset += 1;
                    }
                    break;
                }
                min_offset -= 1;
            }
        }
        for i in 0..rows_to_move.max(1) {
            let (cy, top) = (self.current, self.top);
            self.current = self.current.saturating_add_signed(direction).min(found - 1);
            self.constrain(&pattern);
            if cy == self.current {
                break;
            }
            if i > 0 && (direction > 0 && self.top > max_offset || direction < 0 && (self.top as isize) < min_offset) {
                (self.current, self.top) = (cy, top);
                break;
            }
        }
    }

    /// Scrolls the list the least that shows the pointer with its lines of margin, the items being wrapped.
    fn constrain(&mut self, pattern: &Pattern) {
        let (rows, found, scroll_off, current, top) = (self.list.rows, self.matches.len(), self.opts.scroll_off, self.current, self.top);
        let mut heights = std::collections::HashMap::new();
        self.top = draw::scrolled_lines(top, current, rows, found, scroll_off, &mut |p| {
            *heights.entry(p).or_insert_with(|| draw::wrapped_height(self, pattern, p))
        });
    }

    fn half_page(&self) -> isize {
        (self.list.rows / 2).max(1) as isize
    }

    /// Scrolls the list by a line, up on the screen for 1; where it cannot go on its own the pointer goes with it. As
    /// the original does it.
    fn offset(&mut self, up: isize) {
        let by = if self.opts.layout == Layout::Default { up } else { -up };
        let (rows, found) = (self.list.rows, self.matches.len());
        let wanted = self.top as isize + by;
        let top = wanted.clamp(0, found as isize) as usize;
        let settled = if !self.spans() {
            draw::scrolled(top, self.current, rows, found, self.opts.scroll_off)
        } else {
            let (current, scroll_off) = (self.current, self.opts.scroll_off);
            let opts = self.opts.clone();
            let pattern = Pattern::new(&opts, &self.matches.query);
            draw::scrolled_lines(top, current, rows, found, scroll_off, &mut |p| draw::wrapped_height(self, &pattern, p))
        };
        if settled as isize != wanted {
            self.current = self.current.saturating_add_signed(by).min(found.saturating_sub(1));
        }
        self.top = top;
    }

    fn to_selected(&mut self, next: bool) {
        let n = self.matches.len();
        if self.selected.is_empty() || n == 0 {
            return;
        }
        let backwards = (self.opts.layout == Layout::Default) == next;
        for i in 1..n {
            let at = if backwards { (self.current + n - i) % n } else { (self.current + i) % n };
            if self.matches.get(at).is_some_and(|(id, _)| self.selected.contains_key(&id)) {
                self.current = at;
                return;
            }
        }
    }

    fn all(&mut self, kind: Kind) {
        let found = self.matches.found;
        let matched: Vec<usize> = (0..found).filter_map(|at| self.matches.matched(at).map(|(id, _)| id)).collect();
        match kind {
            Kind::SelectAll => {
                for id in matched {
                    if !self.select(id) {
                        break;
                    }
                }
            }
            Kind::DeselectAll => matched.into_iter().for_each(|id| self.deselect(id)),
            _ => {
                let (chosen, others): (Vec<usize>, Vec<usize>) = matched.into_iter().partition(|id| self.selected.contains_key(id));
                chosen.into_iter().for_each(|id| self.deselect(id));
                for id in others {
                    if !self.select(id) {
                        break;
                    }
                }
            }
        }
    }

    /// Takes the line under the pointer, or with `multi` the chosen ones, out of the input.
    fn exclude(&mut self, multi: bool) {
        let mut gone = if multi { self.chosen() } else { Vec::new() };
        if gone.is_empty() {
            let Some((id, _)) = self.matches.get(self.current) else { return };
            gone.push(id);
            self.deselect(id);
        } else {
            self.selected.clear();
            self.changes += 1;
        }
        self.matcher.deny(&gone);
        self.forget_search();
    }

    fn change_pointer(&mut self, pointer: &str) {
        if text_width(pointer) <= 2 {
            self.change(|o| {
                o.pointer = Some(pointer.to_string());
                // the original leaves the gutter blank from then on
                if o.unicode || o.gutter.is_some() {
                    o.gutter = Some(" ".into());
                }
            });
        }
    }

    /* ------------------------------------------------------------------------------------------------------- keys */

    fn rebind(&mut self, list: &str, one: impl Fn(&mut Ui, Trigger)) {
        for (trigger, _) in bind::chords(list, "").unwrap_or_default() {
            one(self, trigger);
        }
    }

    /// `trigger(...)`: does what the keys and events named do, none of them inside itself.
    fn trigger(&mut self, list: &str, window: &mut Window) -> Option<Outcome> {
        let chords: Vec<Trigger> = bind::chords(list, "").unwrap_or_default().into_iter().map(|c| c.0).collect();
        for (i, chord) in chords.iter().enumerate() {
            if self.triggering.contains(chord) {
                continue;
            }
            let Some(actions) = self.keymap.get(chord).cloned() else { continue };
            let blocked = self.wait.is_some();
            self.triggering.push(*chord);
            let outcome = self.actions(actions, window);
            self.triggering.pop();
            if outcome.is_some() {
                return outcome;
            }
            if !blocked && self.wait.is_some() {
                let rest: Vec<Action> = chords[i + 1..]
                    .iter()
                    .filter(|c| !self.triggering.contains(c))
                    .filter_map(|c| self.keymap.get(c))
                    .flatten()
                    .cloned()
                    .collect();
                if let Some(wait) = &mut self.wait {
                    wait.pending.extend(rest);
                }
                break;
            }
        }
        None
    }

    /* ---------------------------------------------------------------------------------------------------- commands */

    /// The shell with a command to run and what it is to know.
    fn command(&self, job: &Job) -> Command {
        let mut command = Command::new(&self.shell[0]);
        command.args(&self.shell[1..]).arg(OsString::from_vec(job.command.clone())).envs(job.env.iter().map(|(k, v)| (*k, v)));
        command
    }

    /// What a command writes. It is run even when there is no line for its placeholders.
    fn captured(&mut self, template: &str, window: &mut Window) -> Vec<u8> {
        let Some(job) = self.job(template, false, false, window.top) else { return Vec::new() };
        let output = self.command(&job).stdin(Stdio::null()).stderr(Stdio::null()).output();
        remove_files(&job);
        output.map(|o| o.stdout).unwrap_or_default()
    }

    fn captured_line(&mut self, template: &str, window: &mut Window) -> String {
        let body = self.captured(template, window);
        let first = body.split(|&b| b == b'\n').next().unwrap_or_default();
        String::from_utf8_lossy(trimmed(first)).into_owned()
    }

    /// Gives the terminal to a command until it ends.
    fn execute(&mut self, template: &str, multi: bool, window: &mut Window) {
        let Some(job) = self.job(template, multi, true, window.top) else { return };
        let mut command = self.command(&job);
        let ran = window.lend(self, |tty| -> io::Result<()> {
            command.stdin(tty.handle()?);
            // what is redirected stays so; what is not a terminal is replaced by it
            if !io::IsTerminal::is_terminal(&io::stdout()) {
                command.stdout(tty.handle()?);
            }
            if !io::IsTerminal::is_terminal(&io::stderr()) {
                command.stderr(tty.handle()?);
            }
            command.status()?;
            Ok(())
        });
        // a command that cannot be started leaves nothing to do
        let _ = ran;
        remove_files(&job);
    }

    /// Reads the input anew from the output of a command.
    pub(super) fn reload(&mut self, job: Job, sync: bool) {
        let separator = if self.opts.read0 { 0 } else { b'\n' };
        let (to, feed) = mpsc::channel();
        let text = String::from_utf8_lossy(&job.command).into_owned();
        let Ok(waker) = self.waker.try_clone() else { return };
        match items::reload(&self.shell, job.command, job.env, job.files, separator, self.opts.header_lines, to, waker) {
            Ok(running) => {
                self.feed = feed;
                // the one before is killed
                self.running = Some(running);
                self.pending = Some(Pending { sync, ..Pending::default() });
                self.reloaded = text;
                self.failed = false;
                self.reading = true;
            }
            Err(_) => {
                self.reloaded = text;
                self.failed = true;
            }
        }
    }

    /* ----------------------------------------------------------------------------------------------------- preview */

    fn window_shown(&self) -> bool {
        draw::areas(&self.opts, self.screen.width, self.screen.height).1.is_some()
    }

    fn preview_there(&mut self) -> bool {
        if self.preview.is_none() {
            let Ok(waker) = self.waker.try_clone() else { return false };
            self.preview = Some(Preview::new(Runner::start(self.shell.clone(), waker)));
        }
        true
    }

    /// The layout changed: the window is drawn anew, and its command is run again when there is a window now.
    fn relaid(&mut self, _window: &mut Window) {
        if !self.preview_there() {
            return;
        }
        self.previewing = None;
        self.windowed = false;
        self.screen.forget();
        self.redraw_preview();
        if !self.window_shown() {
            if let Some(preview) = &self.preview {
                preview.run(None);
            }
        }
    }

    fn show_preview(&mut self, show: bool, window: &mut Window) {
        let there = self.window_shown();
        let command = self.opts.preview.as_ref().is_some_and(|c| !c.is_empty());
        if show == there || (show && !command) {
            return;
        }
        self.change(|o| {
            o.preview_forced = false;
            o.preview_window.set_hidden(!show);
        });
        self.relaid(window);
    }

    /// `preview(...)`: runs another command in the window once, opening the window for it if need be.
    fn preview_once(&mut self, template: &str, window: &mut Window) {
        if !self.preview_there() {
            return;
        }
        if !self.window_shown() {
            self.change(|o| {
                o.preview_forced = true;
                o.preview_window.set_hidden(false);
            });
            self.screen.forget();
        }
        // the command of `--preview` is not to take its place right away
        if let Some(own) = self.opts.preview.clone() {
            self.previewing = Some(self.preview_state(&own));
            self.windowed = true;
        }
        let opts = self.opts.clone();
        let placed = draw::areas(&opts, self.screen.width, self.screen.height).1;
        let job = self.preview_job(template, placed.as_ref(), window.top);
        if let Some(preview) = &self.preview {
            preview.run(job);
        }
    }

    fn change_preview_window(&mut self, arg: &str, window: &mut Window) {
        let (now, first) = (&self.opts.preview_window, &self.initial_window);
        let mut spec: PreviewWindow = first.clone();
        (spec.wrap, spec.wrap_word) = (now.wrap, now.wrap_word);
        let mut parts: Vec<&str> = arg.split('|').collect();
        if !parts[0].is_empty() && first.hidden {
            spec.hidden = false;
        }
        // it was checked when the bindings were read
        let _ = spec.parse(parts[0]);
        if parts.len() > 1 {
            parts.rotate_left(1);
            let next = parts.join("|");
            for list in self.keymap.values_mut() {
                for action in list.iter_mut().filter(|a| a.kind == Kind::ChangePreviewWindow && a.arg == arg) {
                    action.arg.clone_from(&next);
                }
            }
        }
        let was_there = self.window_shown();
        let forced = self.opts.preview_forced && was_there;
        let scroll = spec.scroll != self.opts.preview_window.scroll;
        let follow = spec.follow;
        let same = format!("{spec:?}") == format!("{:?}", self.opts.preview_window);
        self.change(|o| {
            o.preview_forced = forced;
            o.preview_window = spec;
        });
        if !same && self.preview.is_some() {
            self.screen.forget();
            self.redraw_preview();
            match (was_there, self.window_shown()) {
                (false, true) => self.previewing = None,
                (true, false) => self.relaid(window),
                _ => {}
            }
        }
        if scroll {
            self.scroll_to_start();
        }
        if let Some(preview) = &mut self.preview {
            preview.follow(follow);
        }
    }

    /// Shows the preview from the line its `+SCROLL` asks for.
    fn scroll_to_start(&mut self) {
        let focus = self.matches.get(self.current).map(|(id, _)| id);
        let line = focus.map(|id| self.line(id).to_vec());
        let header_lines = self.opts.header_lines;
        self.with_preview(|preview, placed, opts, theme| {
            if let Some(placed) = placed {
                let item = crate::placeholder::Item { index: focus.map(|id| header_lines + id), line: line.as_deref().unwrap_or_default() };
                let start = preview::start_line(Some(placed), opts, &[item]);
                preview.scroll_to(start as isize, placed, opts, theme);
            }
        });
    }

    fn scroll_by(&mut self, kind: Kind) {
        self.with_preview(|preview, placed, opts, theme| {
            let Some(placed) = placed else { return };
            let height = placed.inner.height as isize;
            match kind {
                Kind::PreviewTop => preview.scroll_to(0, placed, opts, theme),
                Kind::PreviewBottom => preview.scroll_to(preview.length() as isize - height, placed, opts, theme),
                Kind::PreviewUp => preview.scroll(-1, placed, opts, theme),
                Kind::PreviewDown => preview.scroll(1, placed, opts, theme),
                Kind::PreviewPageUp => preview.scroll(-height, placed, opts, theme),
                Kind::PreviewPageDown => preview.scroll(height, placed, opts, theme),
                Kind::PreviewHalfPageUp => preview.scroll(-(height / 2), placed, opts, theme),
                _ => preview.scroll(height / 2, placed, opts, theme),
            }
        });
    }
}

/// The text of a header or footer given while running; none when it is empty.
fn text_of(text: &[u8]) -> Option<Vec<u8>> {
    // one newline at the end is dropped where the lines are taken apart
    (!matches!(text, b"" | b"\n")).then(|| text.to_vec())
}

fn remove_files(job: &Job) {
    for file in &job.files {
        // our own temporary files, made for this one command
        let _ = std::fs::remove_file(file);
    }
}
