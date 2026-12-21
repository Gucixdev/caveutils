//! The contexts 1 to 8 ("workspaces"): which are open, which is on the screen, which was left last, which was closed last. What a context
//! keeps is `T`; the one on the screen lives outside, and is handed in when it is put away.

pub const CONTEXTS: usize = 8;

pub struct Contexts<T> {
    /// The open contexts that are not on the screen.
    slots: [Option<T>; CONTEXTS],
    /// The context on the screen, 0 to 7.
    pub active: usize,
    /// The one `close` took out last, for `reopen`.
    closed: Option<(usize, T)>,
    /// The context that was on the screen before this one: closing this one goes back there.
    last: Option<usize>,
}

impl<T> Contexts<T> {
    pub fn new() -> Self {
        Contexts { slots: std::array::from_fn(|_| None), active: 0, closed: None, last: None }
    }

    pub fn is_open(&self, which: usize) -> bool {
        which == self.active || self.slots[which].is_some()
    }

    /// The open contexts that are not on the screen, with their numbers.
    pub fn others(&self) -> impl Iterator<Item = (usize, &T)> {
        self.slots.iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|s| (i, s)))
    }

    /// Starts with `active` on the screen and the contexts of `others` open, as a session was left.
    pub fn restored(active: usize, others: impl IntoIterator<Item = (usize, T)>) -> Self {
        let mut c = Contexts::new();
        c.active = active;
        for (which, kept) in others {
            if which != active {
                c.slots[which] = Some(kept);
            }
        }
        c
    }

    /// The open context after (or before) the one on the screen; the same one when no other is open.
    pub fn neighbour(&self, forward: bool) -> usize {
        let step = if forward { 1 } else { CONTEXTS - 1 };
        (1..CONTEXTS).map(|i| (self.active + step * i) % CONTEXTS).find(|&i| self.slots[i].is_some()).unwrap_or(self.active)
    }

    /// Context `to` goes on the screen and `here`, the one that was, is put away. Gives what `to` kept, or nothing
    /// for a context that is not open yet: it starts as the one before it was.
    pub fn switch(&mut self, to: usize, here: T) -> Option<T> {
        if to == self.active {
            return None;
        }
        self.slots[self.active] = Some(here);
        self.last = Some(self.active);
        self.active = to;
        self.slots[to].take()
    }

    /// Tab (`forward`) or Shift and Tab: the neighbour; alone, Tab opens the next context.
    pub fn cycle(&mut self, forward: bool, here: T) -> Option<T> {
        let next = self.neighbour(forward);
        let to = if next == self.active && forward { (self.active + 1) % CONTEXTS } else { next };
        self.switch(to, here)
    }

    /// Only a context that has an open neighbour can be closed.
    pub fn can_close(&self) -> bool {
        self.neighbour(true) != self.active
    }

    /// Closes the one on the screen, keeping `here` for `reopen`, and gives what the next one kept: the context that
    /// was on the screen before this one if it is still open, else the next open one.
    pub fn close(&mut self, here: T) -> Option<T> {
        let neighbour = self.neighbour(true);
        if neighbour == self.active {
            return None;
        }
        let next = self.last.filter(|&l| self.slots[l].is_some()).unwrap_or(neighbour);
        self.last = None;
        self.closed = Some((self.active, here));
        self.active = next;
        self.slots[next].take()
    }

    /// The context closed last, back in its place if that is free; `here` is put away. Without one, `here` comes back.
    pub fn reopen(&mut self, here: T) -> Result<T, T> {
        match self.closed.take() {
            Some((at, kept)) if at != self.active && self.slots[at].is_none() => {
                self.slots[self.active] = Some(here);
                self.last = Some(self.active);
                self.active = at;
                Ok(kept)
            }
            other => {
                self.closed = other;
                Err(here)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_comes_back_as_it_was_left() {
        let mut c = Contexts::restored(2, [(0, "a"), (2, "ignored"), (5, "b")]);
        assert_eq!((c.active, c.others().collect::<Vec<_>>()), (2, vec![(0, &"a"), (5, &"b")]));
        assert_eq!(c.switch(5, "here"), Some("b"));
        assert_eq!(c.others().map(|(i, _)| i).collect::<Vec<_>>(), [0, 2]);
    }

    #[test]
    fn a_new_context_starts_where_the_old_one_is() {
        let mut c = Contexts::new();
        assert_eq!(c.switch(1, "a"), None);
        assert_eq!((c.active, c.is_open(0), c.is_open(1), c.is_open(2)), (1, true, true, false));
        assert_eq!(c.switch(0, "b"), Some("a"));
        assert_eq!(c.switch(0, "c"), None, "the same context again does nothing");
    }

    #[test]
    fn tab_goes_around_the_open_ones_and_alone_opens_a_new_one() {
        let mut c = Contexts::new();
        assert_eq!(c.cycle(true, 0), None);
        assert_eq!(c.active, 1);
        assert_eq!(c.cycle(true, 1), Some(0));
        assert_eq!(c.cycle(true, 0), Some(1));
        assert_eq!(c.cycle(false, 1), Some(0));
        assert_eq!(c.active, 0);
    }

    #[test]
    fn w_closes_one_context_and_r_brings_it_back() {
        let mut c = Contexts::new();
        assert!(!c.can_close());
        assert_eq!(c.close(0), None);
        assert_eq!(c.active, 0);
        c.switch(2, 10);
        assert!(c.can_close());
        assert_eq!(c.close(20), Some(10));
        assert_eq!((c.active, c.is_open(2)), (0, false));
        assert_eq!(c.reopen(11), Ok(20));
        assert_eq!((c.active, c.is_open(0), c.is_open(2)), (2, true, true));
        assert_eq!(c.reopen(21), Err(21), "nothing is closed any more");
    }

    #[test]
    fn closing_goes_back_to_the_context_left_last() {
        let mut c = Contexts::new();
        c.switch(1, 10); // 0 -> 1
        c.switch(2, 11); // 1 -> 2
        c.switch(1, 12); // 2 -> 1 (the one before was 2)
        c.switch(2, 13); // 1 -> 2: left last is 1
        assert_eq!(c.close(14), Some(13), "back to 1, not to the next one, 3 is not open and 0 would be");
        assert_eq!(c.active, 1);
        assert_eq!(c.close(15), Some(10), "no last one now: the next open one, 0");
        assert_eq!(c.active, 0);
    }

    #[test]
    fn a_closed_place_that_is_taken_stays_closed() {
        let mut c = Contexts::new();
        c.switch(2, 0);
        c.close(1);
        c.switch(2, 2);
        assert_eq!(c.reopen(3), Err(3));
    }
}
