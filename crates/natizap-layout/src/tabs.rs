//! A pane's tabs: the chats it holds, one of them on screen, as an
//! editor's pane holds files. A chat merely looked at takes the pane's
//! one passing tab, which the next chat looked at takes over; a tab is
//! kept once it is used.

/// The tabs of a pane, the one shown and the passing one. A pane may hold
/// none, showing nothing until a chat is opened in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tabs<T> {
    items: Vec<T>,
    active: usize,
    passing: Option<usize>,
}

impl<T> Default for Tabs<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            active: 0,
            passing: None,
        }
    }
}

impl<T: PartialEq> Tabs<T> {
    /// Tabs holding `items`, all kept, `active` shown; past the end, the
    /// last.
    #[must_use]
    pub fn from_items(items: Vec<T>, active: usize) -> Self {
        let active = active.min(items.len().saturating_sub(1));
        Self {
            items,
            active,
            passing: None,
        }
    }

    /// These tabs with the one at `index` passing, if there is one there.
    #[must_use]
    pub fn passing_at(mut self, index: Option<usize>) -> Self {
        self.passing = index.filter(|index| *index < self.items.len());
        self
    }

    /// The tabs, left to right, to change in place: a chat renamed
    /// while its tab waits must not be reopened to show the new name.
    pub fn items_mut(&mut self) -> &mut [T] {
        &mut self.items
    }

    /// Every tab, left to right.
    #[must_use]
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// Whether there are no tabs.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Where the tab shown is.
    #[must_use]
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// The tab shown, if there is one.
    #[must_use]
    pub fn active(&self) -> Option<&T> {
        self.items.get(self.active)
    }

    /// Where the passing tab is, if there is one.
    #[must_use]
    pub fn passing_index(&self) -> Option<usize> {
        self.passing
    }

    /// Where `item` is, if it is a tab.
    #[must_use]
    pub fn position(&self, item: &T) -> Option<usize> {
        self.items.iter().position(|known| known == item)
    }

    /// Shows `item` in a kept tab of its own, right of the one shown; the
    /// tab already holding it when there is one, kept from now on.
    pub fn open(&mut self, item: T) {
        if let Some(at) = self.position(&item) {
            self.active = at;
            self.keep(at);
            return;
        }
        let at = self.beside();
        self.put(at, item);
    }

    /// Shows `item`, as a click in the chat list does: in the passing tab,
    /// taking it over, or in a new passing tab right of the one shown; the
    /// tab already holding it when there is one.
    pub fn look_at(&mut self, item: T) {
        if let Some(at) = self.position(&item) {
            self.active = at;
        } else if let Some(at) = self.passing {
            self.items[at] = item;
            self.active = at;
        } else {
            let at = self.beside();
            self.put(at, item);
            self.passing = Some(at);
        }
    }

    /// Keeps the tab at `index`, if it was passing.
    pub fn keep(&mut self, index: usize) {
        if self.passing == Some(index) {
            self.passing = None;
        }
    }

    /// Shows the tab at `index`; whether there is one.
    pub fn activate(&mut self, index: usize) -> bool {
        let there = index < self.items.len();
        if there {
            self.active = index;
        }
        there
    }

    /// Shows the tab `delta` places along, wrapping round the ends.
    pub fn step(&mut self, delta: isize) {
        let count = self.items.len();
        if count == 0 {
            return;
        }
        let count = isize::try_from(count).unwrap_or(isize::MAX);
        let at = isize::try_from(self.active).unwrap_or(0) + delta;
        self.active = usize::try_from(at.rem_euclid(count)).unwrap_or(0);
    }

    /// Takes the tab at `index` out; the tab right of it is shown if it
    /// was, or the one left of it at the end.
    pub fn take(&mut self, index: usize) -> Option<T> {
        if index >= self.items.len() {
            return None;
        }
        let item = self.items.remove(index);
        if index < self.active || self.active >= self.items.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.passing = match self.passing {
            Some(at) if at == index => None,
            Some(at) if at > index => Some(at - 1),
            other => other,
        };
        Some(item)
    }

    /// Puts `item` in as a kept tab at `index`, shown; moved there when it
    /// is a tab already.
    pub fn insert(&mut self, index: usize, item: T) {
        if let Some(at) = self.position(&item) {
            let _ = self.take(at);
        }
        let at = index.min(self.items.len());
        self.put(at, item);
    }

    /// Where a new tab goes: right of the one shown.
    fn beside(&self) -> usize {
        if self.items.is_empty() {
            0
        } else {
            self.active + 1
        }
    }

    /// Puts `item` in as a kept tab at `at`, shown.
    fn put(&mut self, at: usize, item: T) {
        self.items.insert(at, item);
        self.active = at;
        if let Some(passing) = self.passing.as_mut()
            && *passing >= at
        {
            *passing += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Tabs;

    fn holding(items: &[&'static str], active: usize) -> Tabs<&'static str> {
        Tabs::from_items(items.to_vec(), active)
    }

    #[test]
    fn opens_a_kept_tab_beside_the_one_shown_or_shows_the_one_holding_it() {
        let mut tabs = holding(&["a", "b"], 0);
        tabs.open("c");
        assert_eq!(tabs.items(), ["a", "c", "b"]);
        assert_eq!(tabs.active(), Some(&"c"));
        tabs.open("b");
        assert_eq!(tabs.items(), ["a", "c", "b"]);
        assert_eq!(tabs.active(), Some(&"b"));
        assert_eq!(tabs.passing_index(), None);
    }

    #[test]
    fn chats_looked_at_take_turns_in_one_passing_tab() {
        let mut tabs = holding(&["a"], 0);
        tabs.look_at("b");
        tabs.look_at("c");
        assert_eq!(tabs.items(), ["a", "c"]);
        assert_eq!(tabs.passing_index(), Some(1));
        tabs.look_at("a");
        assert_eq!((tabs.items().len(), tabs.active()), (2, Some(&"a")));
        tabs.keep(1);
        tabs.look_at("d");
        assert_eq!(tabs.items(), ["a", "d", "c"]);
        assert_eq!(tabs.passing_index(), Some(1));
    }

    #[test]
    fn a_kept_tab_opened_before_the_passing_one_leaves_it_passing() {
        let mut tabs = holding(&["a"], 0);
        tabs.look_at("b");
        let _ = tabs.activate(0);
        tabs.open("c");
        assert_eq!(tabs.items(), ["a", "c", "b"]);
        assert_eq!(tabs.passing_index(), Some(2));
        let _ = tabs.take(0);
        assert_eq!(tabs.passing_index(), Some(1));
        let _ = tabs.take(1);
        assert_eq!(tabs.passing_index(), None);
    }

    #[test]
    fn closing_a_tab_shows_its_neighbour() {
        let mut tabs = holding(&["a", "b", "c"], 1);
        assert_eq!(tabs.take(1), Some("b"));
        assert_eq!(tabs.active(), Some(&"c"));
        assert_eq!(tabs.take(1), Some("c"));
        assert_eq!(tabs.active(), Some(&"a"));
        let mut tabs = holding(&["a", "b", "c"], 2);
        let _ = tabs.take(0);
        assert_eq!(tabs.active(), Some(&"c"));
        let _ = tabs.take(0);
        let _ = tabs.take(0);
        assert!(tabs.is_empty());
        assert_eq!(tabs.active(), None);
    }

    #[test]
    fn steps_round_the_ends_and_moves_a_tab() {
        let mut tabs = holding(&["a", "b", "c"], 0);
        tabs.step(-1);
        assert_eq!(tabs.active(), Some(&"c"));
        tabs.step(1);
        assert_eq!(tabs.active(), Some(&"a"));
        tabs.insert(3, "a");
        assert_eq!(tabs.items(), ["b", "c", "a"]);
        assert_eq!(tabs.active(), Some(&"a"));
    }
}
