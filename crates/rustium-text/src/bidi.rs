//! Character-level bidirectional groundwork (ADR-0009).
//!
//! A deliberately minimal subset of UAX #9 (Unicode Bidirectional
//! Algorithm):
//!
//! - Characters classify as [`BidiClass::L`] (strong
//!   left-to-right), [`BidiClass::R`] (strong right-to-left) or
//!   [`BidiClass::Neutral`].
//! - Neutral characters resolve to the adjacent strong class
//!   (surrounded by two different strong classes or nothing: they stay
//!   neutral, treated as L).
//! - Contiguous right-to-left runs are reversed for visual order.
//!
//! This is groundwork, not conformance: no embedding levels, no
//! paragraph direction, no paired brackets, no UAX #14 line-breaking
//! interaction. LTR-only and mixed-direction text within one level is
//! handled; a document that mixes *paragraph* directions behaves as
//! LTR. Full UAX #9 is a later phase.

/// The character-level bidirectional class subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BidiClass {
    /// Strong left-to-right (Latin, Cyrillic, Greek, …).
    L,
    /// Strong right-to-left (Hebrew, Arabic, …).
    R,
    /// Neutral: resolves to adjacent strong classes.
    Neutral,
}

/// Classifies one character (subset: the RTL scripts the groundwork
/// supports; everything non-L is R or neutral).
#[must_use]
pub fn class_of(c: char) -> BidiClass {
    // ASCII letters/digits: strong L (digits are technically EN/AN, but
    // at this level they attach to the L run).
    if c.is_ascii_alphanumeric() {
        return BidiClass::L;
    }
    match c {
        // Hebrew block U+0590..U+05FF; Arabic block U+0600..U+06FF plus
        // its presentation forms U+FB50..U+FDFF, U+FE70..U+FEFF.
        '\u{0590}'..='\u{05FF}'
        | '\u{0600}'..='\u{06FF}'
        | '\u{FB50}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFF}' => BidiClass::R,
        // Latin and Cyrillic letters: strong L.
        c if c.is_alphabetic() => BidiClass::L,
        _ => BidiClass::Neutral,
    }
}

/// Resolves a line to its visual order: neutral characters inherit the
/// adjacent strong direction and right-to-left runs are reversed.
///
/// The result is what a left-to-right line renderer draws, character
/// for character.
#[must_use]
pub fn resolve_visual(text: &str) -> String {
    // Pass 1: resolve neutrals to the adjacent strong class (L wins
    // ties, matching the groundwork's LTR default).
    let mut resolved: Vec<(char, BidiClass)> = text.chars().map(|c| (c, class_of(c))).collect();
    let mut index = 0;
    while index < resolved.len() {
        if resolved[index].1 != BidiClass::Neutral {
            index += 1;
            continue;
        }
        // Find the run of neutrals and the strong classes around it.
        let start = index;
        while index < resolved.len() && resolved[index].1 == BidiClass::Neutral {
            index += 1;
        }
        let before = if start == 0 {
            BidiClass::L
        } else {
            resolved[start - 1].1
        };
        let after = if index == resolved.len() {
            BidiClass::L
        } else {
            resolved[index].1
        };
        let target = if before == BidiClass::R && after == BidiClass::R {
            BidiClass::R
        } else {
            BidiClass::L
        };
        for slot in &mut resolved[start..index] {
            slot.1 = target;
        }
    }
    // Pass 2: reverse contiguous R runs for visual order.
    let mut out = String::with_capacity(text.len());
    let mut run = Vec::new();
    for (c, class) in resolved {
        if class == BidiClass::R {
            run.push(c);
        } else {
            out.extend(run.drain(..).rev());
            out.push(c);
        }
    }
    out.extend(run.drain(..).rev());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_are_partitioned() {
        assert_eq!(class_of('a'), BidiClass::L);
        assert_eq!(class_of('Ж'), BidiClass::L);
        assert_eq!(class_of('5'), BidiClass::L);
        assert_eq!(class_of('\u{05d0}'), BidiClass::R); // Hebrew alef
        assert_eq!(class_of('\u{0627}'), BidiClass::R); // Arabic alef
        assert_eq!(class_of(' '), BidiClass::Neutral);
        assert_eq!(class_of('-'), BidiClass::Neutral);
        assert_eq!(class_of('('), BidiClass::Neutral);
    }

    #[test]
    fn pure_ltr_is_identity() {
        assert_eq!(resolve_visual("Hello world 123"), "Hello world 123");
        assert_eq!(resolve_visual("Привет мир"), "Привет мир");
    }

    #[test]
    fn rtl_run_is_reversed() {
        // Hebrew alef..gimel stored a..g; visual order reverses them.
        let hebrew = "\u{05d0}\u{05d1}\u{05d2}\u{05d3}";
        assert_eq!(resolve_visual(hebrew), "\u{05d3}\u{05d2}\u{05d1}\u{05d0}");
    }

    #[test]
    fn neutrals_inside_rtl_take_the_rtl_direction() {
        // "a HEBREW-DASH HEBREW b": the dash sits between two strong R
        // characters and belongs to the RTL run visually.
        let line = "a \u{05d0}-\u{05d1} b";
        // Neutrals adjacent to L stay L; the dash is between two R.
        assert_eq!(resolve_visual(line), "a \u{05d1}-\u{05d0} b");
    }

    #[test]
    fn neutrals_between_l_and_r_stay_l() {
        // Strong R run, then an L-adjacent neutral, then L text.
        let line = "\u{05d0}\u{05d1} x y";
        assert_eq!(resolve_visual(line), "\u{05d1}\u{05d0} x y");
    }

    #[test]
    fn empty_is_identity() {
        assert_eq!(resolve_visual(""), "");
    }
}
