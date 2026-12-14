//! Navigation history stack (ADR-0055).
//!
//! A plain URL list with a cursor. Back/forward *return the target
//! URL*; reloading it (fresh session, scripts re-run) is the
//! caller's job — there is no back-forward cache in this milestone.

/// A linear navigation history with back/forward cursor movement.
#[derive(Debug, Clone, Default)]
pub struct NavigationHistory {
    entries: Vec<String>,
    index: Option<usize>,
}

impl NavigationHistory {
    /// Creates an empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of recorded entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no navigation has been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry the cursor currently points at, if any.
    #[must_use]
    pub fn current(&self) -> Option<&str> {
        self.index
            .and_then(|index| self.entries.get(index))
            .map(String::as_str)
    }

    /// Records a navigation to `url`, truncating any forward
    /// entries. Recording the current URL again is a no-op (reloads
    /// do not create duplicate entries).
    pub fn push(&mut self, url: impl Into<String>) {
        let url = url.into();
        if self.current() == Some(url.as_str()) {
            return;
        }
        let at = self.index.map_or(0, |index| index + 1);
        self.entries.truncate(at);
        self.entries.push(url);
        self.index = Some(self.entries.len() - 1);
    }

    /// Whether `back` can move.
    #[must_use]
    pub fn can_back(&self) -> bool {
        self.index.is_some_and(|index| index > 0)
    }

    /// Whether `forward` can move.
    #[must_use]
    pub fn can_forward(&self) -> bool {
        self.index
            .is_some_and(|index| index + 1 < self.entries.len())
    }

    /// Recorded entries in visit order (persistence, ADR-0058).
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// Current cursor position, if any.
    #[must_use]
    pub const fn index(&self) -> Option<usize> {
        self.index
    }

    /// Restores a serialized history (ADR-0058). An out-of-range
    /// index clamps to the last entry; empty entries yield an
    /// empty history.
    #[must_use]
    pub fn restore(entries: Vec<String>, index: Option<usize>) -> Self {
        let index = if entries.is_empty() {
            None
        } else {
            Some(index.unwrap_or(entries.len() - 1).min(entries.len() - 1))
        };
        Self { entries, index }
    }

    /// Moves one step back and returns the URL to load, if any.
    pub fn back(&mut self) -> Option<&str> {
        let index = self.index?;
        if index == 0 {
            return None;
        }
        self.index = Some(index - 1);
        self.current()
    }

    /// Moves one step forward and returns the URL to load, if any.
    pub fn forward(&mut self) -> Option<&str> {
        let index = self.index?;
        if index + 1 >= self.entries.len() {
            return None;
        }
        self.index = Some(index + 1);
        self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_back_forward_and_truncation() {
        let mut history = NavigationHistory::new();
        assert!(history.is_empty());
        assert_eq!(history.current(), None);
        assert_eq!(history.back(), None);

        history.push("https://a.example/");
        history.push("https://b.example/");
        history.push("https://c.example/");
        assert_eq!(history.len(), 3);
        assert_eq!(history.current(), Some("https://c.example/"));
        assert!(history.can_back());
        assert!(!history.can_forward());

        assert_eq!(history.back(), Some("https://b.example/"));
        assert_eq!(history.back(), Some("https://a.example/"));
        assert_eq!(history.back(), None);
        assert!(!history.can_back());
        assert!(history.can_forward());

        assert_eq!(history.forward(), Some("https://b.example/"));
        // Navigating anew truncates the forward entry (c).
        history.push("https://d.example/");
        assert_eq!(history.current(), Some("https://d.example/"));
        assert!(!history.can_forward());
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn pushing_current_url_is_a_no_op() {
        let mut history = NavigationHistory::new();
        history.push("https://a.example/");
        history.push("https://a.example/");
        assert_eq!(history.len(), 1);
        assert!(!history.can_back());
    }
}
