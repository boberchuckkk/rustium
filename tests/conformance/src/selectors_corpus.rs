//! CSS Selectors corpus runner.
//!
//! The corpus lives in `css-selectors/*.dat` and is a generated corpus
//! (see the README in that directory for provenance and format). Each
//! case parses an HTML document with `rustium-html`, parses selectors
//! with `rustium-css`, matches them with `rustium-style`, and compares
//! the matched element ids against the expected set.
//!
//! Only id-bearing elements are asserted; synthesized `html`/`head`/
//! `body` noise stays out of the expectations unless a case gives those
//! elements ids explicitly.

use std::path::{Path, PathBuf};

use rustium_dom::{NodeId, Tree};

use crate::FileResult;

/// One selector-matching case.
#[derive(Debug, Clone)]
pub struct SelectorCase {
    /// Name in `file#N (description)` form.
    pub name: String,
    /// The case description (`#description` section).
    pub description: String,
    /// The markup to parse (the `#html` section).
    pub html: String,
    /// The selector texts; a case matches if any selector matches
    /// (selector-list semantics).
    pub selectors: Vec<String>,
    /// The expected matched element ids (unordered).
    pub matches: Vec<String>,
}

/// A raw case as parsed from a `.dat` file.
#[derive(Debug, Default)]
struct RawCase {
    description: String,
    html: String,
    selectors: Vec<String>,
    matches: Vec<String>,
}

/// The directory holding the CSS selectors corpus.
#[must_use]
pub fn css_selectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("css-selectors")
}

/// Runs every `.dat` file in the CSS selectors corpus.
///
/// # Panics
/// Panics when the corpus directory is missing or unreadable: that is a
/// packaging bug, not a conformance result, and must fail loudly.
#[must_use]
pub fn run_css_selectors() -> Vec<FileResult> {
    let entries = std::fs::read_dir(css_selectors_dir())
        .expect("css-selectors corpus directory exists and is readable");
    let mut files = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "dat"))
        .collect::<Vec<_>>();
    files.sort();
    files
        .iter()
        .map(|path| run_css_selectors_file(path))
        .collect()
}

/// Runs one CSS selectors corpus file.
#[must_use]
pub fn run_css_selectors_file(path: &Path) -> FileResult {
    let file = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string();
    let mut result = FileResult {
        file: file.clone(),
        ..FileResult::default()
    };
    let Ok(content) = std::fs::read_to_string(path) else {
        result.failures.push("unreadable corpus file".to_string());
        result.record(crate::Outcome {
            file: file.clone(),
            name: file.clone(),
            category: crate::Category::Infra,
            reason: "harness-or-corpus".to_owned(),
        });
        return result;
    };
    let cases = match parse_selector_cases(&content) {
        Ok(cases) => cases,
        Err(error) => {
            result
                .failures
                .push(format!("unparseable corpus file: {error}"));
            result.record(crate::Outcome {
                file: file.clone(),
                name: file.clone(),
                category: crate::Category::Infra,
                reason: "harness-or-corpus".to_owned(),
            });
            return result;
        }
    };
    for (index, case) in cases.iter().enumerate() {
        let name = format!("{file}#{} ({})", index + 1, case.description);
        // Infrastructure parse errors (harness/corpus bugs) are distinct
        // from assertion failures.
        let document = match rustium_html::parse_document(&case.html) {
            Ok(document) => document,
            Err(error) => {
                result
                    .failures
                    .push(format!("{name}: infrastructure parse error: {error}"));
                result.record(crate::Outcome {
                    file: file.clone(),
                    name: name.clone(),
                    category: crate::Category::Infra,
                    reason: "harness-or-corpus".to_owned(),
                });
                continue;
            }
        };
        match run_selector_case(&document.tree, case) {
            Ok(()) => result.record(crate::Outcome {
                file: file.clone(),
                name: name.clone(),
                category: crate::Category::Pass,
                reason: "assertions-match".to_owned(),
            }),
            Err(diagnostic) => {
                result.failures.push(format!("{name}: {diagnostic}"));
                result.record(crate::Outcome {
                    file: file.clone(),
                    name: name.clone(),
                    category: crate::Category::Fail,
                    reason: "assertion-mismatch".to_owned(),
                });
            }
        }
    }
    result
}

/// Parses one `.dat` file into cases.
///
/// Sections: `#description` (optional, may span lines), `#html`
/// (multi-line markup), `#selector` (one line; may repeat for
/// selector-list cases) and `#matches` (whitespace-separated element
/// ids, may span lines). A new case starts at `#html`.
///
/// # Errors
/// Returns an error when a line falls outside any known section.
///
/// # Panics
/// Never; format deviations return `Err`.
pub fn parse_selector_cases(content: &str) -> Result<Vec<SelectorCase>, String> {
    let mut cases = Vec::new();
    let mut current = RawCase::default();
    let mut section = SelectorSection::Header;
    for (number, line) in content.lines().enumerate() {
        // Comment lines (`# …`) are allowed in any section; section
        // headers never contain a space right after the `#`. Blank
        // lines are separators and are skipped (corpus markup and CSS
        // never need them).
        if is_dat_comment(line) || line.is_empty() {
            continue;
        }
        match line {
            l if l.starts_with("#description") => {
                flush_selector_case(&mut cases, current);
                current = RawCase::default();
                let inline = l["#description".len()..].trim();
                current.description.push_str(inline);
                section = SelectorSection::Description;
            }
            "#html" => {
                flush_selector_case(&mut cases, current);
                current = RawCase::default();
                section = SelectorSection::Html;
            }
            "#selector" => {
                section = SelectorSection::Selector;
            }
            "#matches" => section = SelectorSection::Matches,
            _ => match section {
                SelectorSection::Description => {
                    if !current.description.is_empty() {
                        current.description.push(' ');
                    }
                    current.description.push_str(line.trim());
                }
                SelectorSection::Html => {
                    if !current.html.is_empty() {
                        current.html.push('\n');
                    }
                    current.html.push_str(line);
                }
                SelectorSection::Selector => {
                    let selector = line.trim();
                    if selector.is_empty() {
                        return Err(format!("line {number}: empty #selector line"));
                    }
                    current.selectors.push(selector.to_string());
                }
                SelectorSection::Matches => current
                    .matches
                    .extend(line.split_whitespace().map(String::from)),
                SelectorSection::Header => {
                    return Err(format!(
                        "line {number}: unexpected line {line:?} outside any section"
                    ));
                }
            },
        }
    }
    flush_selector_case(&mut cases, current);
    Ok(cases)
}

/// Whether a `.dat` line is a comment (`# …`): a `#` followed by a
/// space, another `#`, or end of line. Section headers (`#html` etc.)
/// never match.
fn is_dat_comment(line: &str) -> bool {
    line.starts_with("# ") || line.starts_with("##") || line == "#"
}

/// Current section inside a selectors `.dat` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectorSection {
    Header,
    Description,
    Html,
    Selector,
    Matches,
}

/// Emits the case accumulated in `current` (when it has content).
fn flush_selector_case(cases: &mut Vec<SelectorCase>, current: RawCase) {
    if current.html.is_empty() {
        return;
    }
    cases.push(SelectorCase {
        name: String::new(), // Named by the runner (file#index).
        description: current.description,
        html: current.html.trim().to_string(),
        selectors: current.selectors,
        matches: current.matches,
    });
}

/// Runs one selector case and compares matched ids.
fn run_selector_case(tree: &Tree, case: &SelectorCase) -> Result<(), String> {
    let mut selectors = Vec::new();
    for text in &case.selectors {
        let selector = rustium_css::parse_selector(text)
            .ok_or_else(|| format!("corpus selector failed to parse: {text}"))?;
        selectors.push(selector);
    }
    if selectors.is_empty() {
        return Err("case has no selectors".to_string());
    }

    let mut matched = Vec::new();
    for (node, id) in id_elements(tree) {
        if selectors
            .iter()
            .any(|selector| rustium_style::selector_matches(tree, node, selector))
        {
            matched.push(id);
        }
    }

    let mut expected = case.matches.clone();
    matched.sort();
    expected.sort();
    if matched == expected {
        return Ok(());
    }
    Err(format!(
        "selector mismatch for [{}]\n--- matched ---\n{}\n--- expected ---\n{}",
        case.selectors.join(", "),
        matched.join(" "),
        expected.join(" ")
    ))
}

/// All elements carrying an `id` attribute, in document order, as
/// `(node, id)` pairs. Only these are asserted.
fn id_elements(tree: &Tree) -> Vec<(NodeId, String)> {
    tree.descendants(tree.document())
        .filter(|&node| tree.is_element(node))
        .filter_map(|node| {
            let id = tree.attribute(node, "id")?.to_string();
            Some((node, id))
        })
        .collect()
}
