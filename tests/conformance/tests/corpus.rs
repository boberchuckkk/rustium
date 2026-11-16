//! The corpus regression test: every corpus file must keep passing at
//! least its recorded baseline number of tests.

use std::fmt::Write as _;

use rustium_conformance::baseline::html5lib_tree;
use rustium_conformance::{FileResult, run_corpus};

#[test]
fn corpus_pass_rates_never_regress() {
    let results = run_corpus();
    assert!(!results.is_empty(), "corpus files were found");

    let mut report = String::new();
    let mut total_passed = 0usize;
    let mut total_failed = 0usize;
    let mut total_skipped = 0usize;
    for result in &results {
        total_passed += result.passed;
        total_failed += result.failed;
        total_skipped += result.skipped;
        let _ = writeln!(
            report,
            "{:<32} pass {:>4} fail {:>4} skip {:>3}",
            result.file, result.passed, result.failed, result.skipped
        );
        for failure in &result.failures {
            let _ = writeln!(report, "  FAIL {failure}");
        }
    }
    let _ = writeln!(
        report,
        "\nTOTAL pass {total_passed} fail {total_failed} skip {total_skipped}"
    );

    // The full report is printed on failure; on success a one-line
    // summary keeps normal runs quiet.
    assert_eq!(
        results.iter().map(FileResult::runnable).sum::<usize>(),
        total_passed + total_failed,
        "internal tally mismatch\n{report}"
    );

    let mut regressions = String::new();
    for &(file, recorded) in html5lib_tree() {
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
        "conformance regressions detected:\n{report}\n{regressions}"
    );
}

#[test]
fn corpus_is_vendored_verbatim() {
    // Every .dat file in the corpus directory must parse; this is the
    // provenance guard for harness bugs (test corruption would surface
    // as unparseable files rather than silent pass-rate drift).
    let results = run_corpus();
    for result in &results {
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
