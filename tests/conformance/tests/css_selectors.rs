//! The CSS selectors corpus regression test: every file must keep
//! passing at least its recorded baseline number of cases, and the
//! corpus must stay machine-readable.

use std::fmt::Write as _;

use rustium_conformance::baseline::css_selectors;
use rustium_conformance::{FileResult, run_css_selectors};

#[test]
fn css_selectors_never_regress() {
    let results = run_css_selectors();
    assert!(!results.is_empty(), "css-selectors corpus files were found");

    let mut report = String::new();
    let mut total_passed = 0usize;
    let mut total_failed = 0usize;
    for result in &results {
        total_passed += result.passed;
        total_failed += result.failed;
        let _ = writeln!(
            report,
            "{:<24} pass {:>4} fail {:>4}",
            result.file, result.passed, result.failed
        );
        for failure in &result.failures {
            let _ = writeln!(report, "  FAIL {failure}");
        }
    }
    let _ = writeln!(report, "\nTOTAL pass {total_passed} fail {total_failed}");

    assert_eq!(
        results.iter().map(FileResult::runnable).sum::<usize>(),
        total_passed + total_failed,
        "internal tally mismatch\n{report}"
    );

    let mut regressions = String::new();
    for &(file, recorded) in css_selectors() {
        let Some(result) = results.iter().find(|result| result.file == file) else {
            let _ = writeln!(regressions, "{file}: missing from corpus run");
            continue;
        };
        if result.passed < recorded {
            let _ = writeln!(
                regressions,
                "{}: passes {} < recorded baseline {recorded}",
                result.file, result.passed
            );
        }
    }
    assert!(
        regressions.is_empty(),
        "CSS selectors regressions detected:\n{report}\n{regressions}"
    );
}

#[test]
fn css_selectors_corpus_is_machine_readable() {
    for result in run_css_selectors() {
        assert!(
            result
                .failures
                .iter()
                .all(|failure| !failure.contains("unparseable")),
            "corpus file {} failed to parse",
            result.file
        );
    }
}
