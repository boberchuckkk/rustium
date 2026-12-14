//! CSS cascade corpus runner.
//!
//! The corpus lives in `css-cascade/*.dat` and is a generated corpus
//! (see the README in that directory for provenance and format). Each
//! case parses an HTML document plus a stylesheet, runs the full
//! pipeline (`rustium-style::recalc`: UA + author cascade, inheritance,
//! initial values), and asserts computed-style properties on elements
//! selected by their `id`.
//!
//! Asserted properties are the ones the implemented property set can
//! express: `color`, `background-color` (via `parse_color`),
//! `font-size` and the `margin-*`/`padding-*` sides (via `parse_length`),
//! and `display` (`block`/`none`).

use std::path::{Path, PathBuf};

use rustium_dom::Tree;
use rustium_style::{ComputedStyle, Display};

use crate::FileResult;

/// One cascade case.
#[derive(Debug, Clone)]
pub struct CascadeCase {
    /// Name in `file#N (description)` form.
    pub name: String,
    /// The case description (`#description` section).
    pub description: String,
    /// The markup to parse (the `#html` section).
    pub html: String,
    /// The author stylesheet text (the `#css` section; may be empty).
    pub css: String,
    /// The computed-style assertions (`#styles` lines).
    pub assertions: Vec<StyleAssertion>,
}

/// One computed-style assertion: `element-id: property=value`.
#[derive(Debug, Clone)]
pub struct StyleAssertion {
    /// The element to assert on (its `id` attribute value).
    pub element_id: String,
    /// The asserted computed property (see the module docs for the
    /// supported keys).
    pub property: String,
    /// The expected value, in the property's corpus text form.
    pub raw: String,
}

/// A raw case as parsed from a `.dat` file.
#[derive(Debug, Default)]
struct RawCase {
    description: String,
    html: String,
    css: String,
    assertions: Vec<StyleAssertion>,
}

/// The directory holding the CSS cascade corpus.
#[must_use]
pub fn css_cascade_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("css-cascade")
}

/// Runs every `.dat` file in the CSS cascade corpus.
///
/// # Panics
/// Panics when the corpus directory is missing or unreadable: that is a
/// packaging bug, not a conformance result, and must fail loudly.
#[must_use]
pub fn run_css_cascade() -> Vec<FileResult> {
    let entries = std::fs::read_dir(css_cascade_dir())
        .expect("css-cascade corpus directory exists and is readable");
    let mut files = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "dat"))
        .collect::<Vec<_>>();
    files.sort();
    files
        .iter()
        .map(|path| run_css_cascade_file(path))
        .collect()
}

/// Runs one CSS cascade corpus file.
#[must_use]
pub fn run_css_cascade_file(path: &Path) -> FileResult {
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
    let cases = match parse_cascade_cases(&content) {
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
        match run_cascade_case(&document.tree, case) {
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
/// (multi-line markup), `#css` (multi-line stylesheet text, may be
/// empty) and `#styles` (one `element-id: property=value` assertion per
/// line). A new case starts at `#html`.
///
/// # Errors
/// Returns an error when a line falls outside any known section or an
/// assertion line is malformed.
///
/// # Panics
/// Never; format deviations return `Err`.
pub fn parse_cascade_cases(content: &str) -> Result<Vec<CascadeCase>, String> {
    let mut cases = Vec::new();
    let mut current = RawCase::default();
    let mut section = CascadeSection::Header;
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
                flush_cascade_case(&mut cases, current);
                current = RawCase::default();
                let inline = l["#description".len()..].trim();
                current.description.push_str(inline);
                section = CascadeSection::Description;
            }
            "#html" => {
                flush_cascade_case(&mut cases, current);
                current = RawCase::default();
                section = CascadeSection::Html;
            }
            "#css" => section = CascadeSection::Css,
            "#styles" => section = CascadeSection::Styles,
            _ => match section {
                CascadeSection::Description => {
                    if !current.description.is_empty() {
                        current.description.push(' ');
                    }
                    current.description.push_str(line.trim());
                }
                CascadeSection::Html => {
                    if !current.html.is_empty() {
                        current.html.push('\n');
                    }
                    current.html.push_str(line);
                }
                CascadeSection::Css => {
                    if !current.css.is_empty() {
                        current.css.push('\n');
                    }
                    current.css.push_str(line);
                }
                CascadeSection::Styles => {
                    let assertion = parse_style_assertion(line)
                        .ok_or_else(|| format!("line {number}: malformed assertion {line:?}"))?;
                    current.assertions.push(assertion);
                }
                CascadeSection::Header => {
                    return Err(format!(
                        "line {number}: unexpected line {line:?} outside any section"
                    ));
                }
            },
        }
    }
    flush_cascade_case(&mut cases, current);
    Ok(cases)
}

/// Whether a `.dat` line is a comment (`# …`): a `#` followed by a
/// space, another `#`, or end of line. Section headers (`#html` etc.)
/// never match.
fn is_dat_comment(line: &str) -> bool {
    line.starts_with("# ") || line.starts_with("##") || line == "#"
}

/// Current section inside a cascade `.dat` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CascadeSection {
    Header,
    Description,
    Html,
    Css,
    Styles,
}

/// Emits the case accumulated in `current` (when it has content).
fn flush_cascade_case(cases: &mut Vec<CascadeCase>, current: RawCase) {
    if current.html.is_empty() {
        return;
    }
    cases.push(CascadeCase {
        name: String::new(), // Named by the runner (file#index).
        description: current.description,
        html: current.html.trim().to_string(),
        css: current.css,
        assertions: current.assertions,
    });
}

/// Parses one `element-id: property=value` assertion line.
fn parse_style_assertion(line: &str) -> Option<StyleAssertion> {
    let (element_id, rest) = line.split_once(':')?;
    let element_id = element_id.trim();
    let (property, raw) = rest.split_once('=')?;
    let (property, raw) = (property.trim(), raw.trim());
    if element_id.is_empty() || property.is_empty() || raw.is_empty() {
        return None;
    }
    Some(StyleAssertion {
        element_id: element_id.to_string(),
        property: property.to_string(),
        raw: raw.to_string(),
    })
}

/// Runs one cascade case: computes styles and checks every assertion.
fn run_cascade_case(tree: &Tree, case: &CascadeCase) -> Result<(), String> {
    let sheet = rustium_css::parse(&case.css);
    let styles = rustium_style::recalc(tree, std::slice::from_ref(&sheet));

    let by_id: std::collections::HashMap<&str, rustium_dom::NodeId> = tree
        .descendants(tree.document())
        .filter(|&node| tree.is_element(node))
        .filter_map(|node| {
            let id = tree.attribute(node, "id")?;
            Some((id, node))
        })
        .collect();

    for assertion in &case.assertions {
        let Some(&node) = by_id.get(assertion.element_id.as_str()) else {
            return Err(format!(
                "assertion references unknown element id {:?}",
                assertion.element_id
            ));
        };
        check_assertion(styles.get(node), assertion)?;
    }
    Ok(())
}

/// Checks one assertion against a computed style.
///
/// # Errors
/// Returns a diagnostic when the value differs (or the corpus uses an
/// unknown property key, which is a corpus bug).
fn check_assertion(style: &ComputedStyle, assertion: &StyleAssertion) -> Result<(), String> {
    let actual = match assertion.property.as_str() {
        "color" => format_color(style.color),
        "background-color" => format_color(style.background_color),
        "display" => match style.display {
            Display::Block => "block",
            Display::Inline => "inline",
            Display::None => "none",
            Display::Flex => "flex",
            Display::Grid => "grid",
        }
        .to_string(),
        "font-size" => format!("{}", style.font_size),
        "margin-top" => format!("{}", style.margin.top),
        "margin-right" => format!("{}", style.margin.right),
        "margin-bottom" => format!("{}", style.margin.bottom),
        "margin-left" => format!("{}", style.margin.left),
        "padding-top" => format!("{}", style.padding.top),
        "padding-right" => format!("{}", style.padding.right),
        "padding-bottom" => format!("{}", style.padding.bottom),
        "padding-left" => format!("{}", style.padding.left),
        other => return Err(format!("unknown assertion property {other:?}")),
    };
    if actual == assertion.raw {
        return Ok(());
    }
    Err(format!(
        "computed mismatch: {}={:?} expected, got {:?}",
        assertion.property, assertion.raw, actual
    ))
}

/// Formats a color as `#rrggbbaa` (always with alpha, matching the
/// `parse_color` corpus text form).
fn format_color(color: rustium_css::Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        color.r, color.g, color.b, color.a
    )
}
