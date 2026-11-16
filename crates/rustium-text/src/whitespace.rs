//! Whitespace processing (CSS text processing for the implemented
//! subset): collapse runs of ASCII whitespace to single spaces and trim
//! leading/trailing whitespace.

/// Collapses runs of ASCII whitespace to single spaces and trims the
/// ends, per CSS whitespace processing for the implemented subset.
#[must_use]
pub fn collapse_whitespace(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_runs_and_trims() {
        assert_eq!(collapse_whitespace("  Hello\n   world  "), "Hello world");
        assert_eq!(collapse_whitespace("one\ttwo"), "one two");
        assert_eq!(collapse_whitespace("   "), "");
        assert_eq!(collapse_whitespace(""), "");
        assert_eq!(collapse_whitespace("a  b   c"), "a b c");
    }
}
