//! Recorded baseline pass counts per corpus file.
//!
//! The regression tests assert that each file passes at least the
//! recorded number of tests; improvements are free to raise the baseline
//! (and should update the matching `docs/conformance/*.md` report).

/// Baseline for the vendored html5lib tree-construction corpus:
/// `(file, passed)` pairs from the recorded run (see
/// `docs/conformance/html5lib-tree.md` for the full report).
///
/// Totals for that run: pass 1842, fail 117, skip 8 (of 1967 tests;
/// 94.0% of the 1959 runnable ones).
#[must_use]
pub fn html5lib_tree() -> &'static [(&'static str, usize)] {
    HTML5LIB_TREE
}

/// Baseline for the generated CSS Selectors corpus (see
/// `docs/conformance/css.md`). Hand-computed expectations; failures are
/// implementation bugs, not accepted conformance gaps.
#[must_use]
pub fn css_selectors() -> &'static [(&'static str, usize)] {
    CSS_SELECTORS
}

/// Baseline for the generated CSS cascade corpus (see
/// `docs/conformance/css.md`). Hand-computed expectations; failures are
/// implementation bugs, not accepted conformance gaps.
#[must_use]
pub fn css_cascade() -> &'static [(&'static str, usize)] {
    CSS_CASCADE
}

const HTML5LIB_TREE: &[(&str, usize)] = &[
    ("adoption01.dat", 17),
    ("adoption02.dat", 4),
    ("blocks.dat", 48),
    ("comments01.dat", 16),
    ("doctype01.dat", 37),
    ("domjs-unsafe.dat", 49),
    ("entities01.dat", 75),
    ("entities02.dat", 26),
    ("foreign-fragment.dat", 66),
    ("html5test-com.dat", 29),
    ("inbody01.dat", 4),
    ("isindex.dat", 4),
    ("main-element.dat", 3),
    ("math.dat", 8),
    ("menuitem-element.dat", 20),
    ("namespace-sensitivity.dat", 1),
    ("noscript01.dat", 18),
    ("pending-spec-changes-plain-text-unsafe.dat", 0),
    ("pending-spec-changes.dat", 3),
    ("plain-text-unsafe.dat", 52),
    ("processing-instructions.dat", 40),
    ("quirks01.dat", 4),
    ("ruby.dat", 21),
    ("scriptdata01.dat", 26),
    ("search-element.dat", 3),
    ("svg.dat", 8),
    ("tables01.dat", 19),
    ("template.dat", 121),
    ("tests1.dat", 107),
    ("tests10.dat", 54),
    ("tests11.dat", 13),
    ("tests12.dat", 2),
    ("tests14.dat", 7),
    ("tests15.dat", 14),
    ("tests16.dat", 191),
    ("tests17.dat", 13),
    ("tests18.dat", 36),
    ("tests19.dat", 106),
    ("tests2.dat", 63),
    ("tests20.dat", 60),
    ("tests21.dat", 23),
    ("tests22.dat", 5),
    ("tests23.dat", 5),
    ("tests24.dat", 8),
    ("tests25.dat", 26),
    ("tests26.dat", 20),
    ("tests3.dat", 24),
    ("tests4.dat", 9),
    ("tests5.dat", 16),
    ("tests6.dat", 52),
    ("tests7.dat", 32),
    ("tests8.dat", 9),
    ("tests9.dat", 27),
    ("tests_innerHTML_1.dat", 80),
    ("tricky01.dat", 9),
    ("void-in-phrasing.dat", 13),
    ("webkit01.dat", 52),
    ("webkit02.dat", 44),
];

const CSS_SELECTORS: &[(&str, usize)] = &[
    ("attribute.dat", 18),
    ("compound.dat", 17),
    ("pseudo.dat", 13),
];

const CSS_CASCADE: &[(&str, usize)] = &[("basic.dat", 14), ("inheritance.dat", 12)];
