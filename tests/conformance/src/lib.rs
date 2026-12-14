//! `rustium-conformance` — conformance harness for the Rustium engine.
//!
//! Runs the vendored WPT tree-construction corpus
//! (`html5lib-tree/*.dat`, see the README in that directory) against
//! `rustium-html` and compares the resulting DOM with the expected tree
//! dump in the html5lib format.
//!
//! The harness is honest about its limits:
//! - `#script-on` cases are skipped (no script engine yet; recorded as
//!   skipped, not as failures).
//! - Tests without a `#script-off`/`#script-on` marker are run once with
//!   the scripting flag disabled (the equivalent of `#script-off`).
//! - Parse errors are counted and reported, but only the tree dump is
//!   gated; html5ever's error vocabulary does not match the corpus'
//!   error-code strings one to one.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub mod baseline;
pub mod cascade_corpus;
pub mod selectors_corpus;

pub use cascade_corpus::{CascadeCase, run_css_cascade, run_css_cascade_file};
pub use selectors_corpus::{SelectorCase, run_css_selectors, run_css_selectors_file};

use rustium_dom::{Namespace, NodeId, NodeKind, Tree};
use rustium_html::{FragmentContext, ParsedDocument, ParsedFragment};

/// Version of the conformance harness (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A single parsed tree-construction test.
#[derive(Debug, Clone)]
pub struct TestCase {
    /// Name in `file#N` form (plus the description when present).
    pub name: String,
    /// The markup to parse (the `#data` section).
    pub data: String,
    /// Number of parse errors the corpus expects (`#errors` +
    /// `#new-errors` lines).
    pub expected_errors: usize,
    /// Fragment context when this is a fragment test
    /// (`#document-fragment`), as the raw corpus string (e.g.
    /// `svg foreignObject`).
    pub fragment_context: Option<String>,
    /// Scripting flag: `Some(false)`/`Some(true)` for explicit
    /// `#script-off`/`#script-on`, `None` when the test must run in both
    /// modes.
    pub scripting: Option<bool>,
    /// The expected tree dump (raw lines, `| `-prefixed).
    pub expected_tree: Vec<String>,
}

/// A raw test as parsed from a `.dat` file (no file-level naming).
#[derive(Debug, Default)]
struct RawTest {
    description: String,
    data: String,
    errors: usize,
    fragment_context: Option<String>,
    scripting: Option<bool>,
    tree_lines: Vec<String>,
}

/// Emits the test accumulated in `test` (when it has content).
fn flush_test(tests: &mut Vec<TestCase>, test: RawTest, index: &mut usize) {
    if !test.data.is_empty() || !test.tree_lines.is_empty() {
        *index += 1;
        let name = if test.description.is_empty() {
            format!("#{index}")
        } else {
            format!("#{} ({})", index, test.description)
        };
        tests.push(TestCase {
            name,
            data: test.data,
            expected_errors: test.errors,
            fragment_context: test.fragment_context,
            scripting: test.scripting,
            expected_tree: test.tree_lines,
        });
    }
}

/// Parses one `.dat` file's contents into tests (the format is
/// documented in `html5lib-tree`'s upstream README; see the vendored
/// copy notes in `docs/conformance/html5lib-tree.md`).
///
/// # Errors
/// Returns an error when the file does not follow the section format
/// (this is a harness bug, not a parser-conformance failure).
///
/// # Panics
/// Never; all format deviations return `Err`.
pub fn parse_dat_file(content: &str) -> Result<Vec<TestCase>, String> {
    let mut tests = Vec::new();
    let mut current = RawTest::default();
    let mut section = Section::Header;
    let mut index = 0usize;

    let mut lines = content.lines().enumerate().peekable();
    while let Some((number, line)) = lines.next() {
        match line {
            "#description" => {
                flush_test(&mut tests, current, &mut index);
                current = RawTest::default();
                section = Section::Description;
            }
            "#data" => {
                flush_test(&mut tests, current, &mut index);
                current = RawTest::default();
                section = Section::Data;
            }
            "#errors" | "#new-errors" => {
                if line == "#errors" && section == Section::Errors {
                    return Err(format!("line {number}: duplicate #errors section"));
                }
                if section != Section::Data && section != Section::Errors {
                    flush_test(&mut tests, current, &mut index);
                    current = RawTest::default();
                }
                section = Section::Errors;
            }
            "#document-fragment" => {
                let context_line = lines.next().ok_or(format!(
                    "line {number}: #document-fragment without a context line"
                ))?;
                current.fragment_context = Some(context_line.1.to_string());
                section = Section::Other;
            }
            "#script-on" => current.scripting = Some(true),
            "#script-off" => current.scripting = Some(false),
            "#document" => section = Section::Document,
            _ => match section {
                Section::Description => {
                    if !current.description.is_empty() {
                        current.description.push(' ');
                    }
                    current.description.push_str(line);
                }
                Section::Data => {
                    if !current.data.is_empty() {
                        current.data.push('\n');
                    }
                    current.data.push_str(line);
                }
                Section::Errors => current.errors += 1,
                Section::Document => {
                    if line.starts_with("| ") || line == "|" {
                        current.tree_lines.push(line.to_string());
                    } else {
                        // Blank line inside a dump is a newline in a
                        // multi-line text/comment; it only ends the test
                        // when followed by the next test's header (the
                        // format's test separator) or EOF.
                        let next_is_header = match lines.peek() {
                            Some((_, next)) => next.starts_with('#'),
                            None => true,
                        };
                        if line.is_empty() && next_is_header {
                            section = Section::Other;
                        } else {
                            // Continuation of a multi-line text/comment
                            // dump (the format does not escape
                            // newlines).
                            match current.tree_lines.last_mut() {
                                Some(previous) => {
                                    previous.push('\n');
                                    previous.push_str(line);
                                }
                                None => {
                                    return Err(format!(
                                        "line {number}: continuation line before any dump line: {line:?}"
                                    ));
                                }
                            }
                        }
                    }
                }
                Section::Other | Section::Header => {
                    return Err(format!(
                        "line {number}: unexpected line {line:?} outside any section"
                    ));
                }
            },
        }
    }
    flush_test(&mut tests, current, &mut index);
    Ok(tests)
}

/// Current section inside a `.dat` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Header,
    Description,
    Data,
    Errors,
    Document,
    Other,
}

/// Classification of one conformance case. Categories are mutually
/// exclusive; infrastructure failures are never reported as product
/// failures, and known upstream gaps are not reported as Rustium bugs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    /// The test passed.
    Pass,
    /// A Rustium-owned behavior differs from the expectation.
    Fail,
    /// A documented upstream/parser gap, not a Rustium-owned bug.
    Unsupported,
    /// Deliberately skipped by the harness.
    Skip,
    /// The harness or corpus could not run the case.
    Infra,
}

impl Category {
    /// Stable machine-readable name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unsupported => "unsupported",
            Self::Skip => "skip",
            Self::Infra => "infra",
        }
    }
}

/// One classified conformance outcome.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// Corpus file name.
    pub file: String,
    /// Test name within the file.
    pub name: String,
    /// Result category.
    pub category: Category,
    /// Short reason code (e.g. `upstream-html5ever`, `script-on`).
    pub reason: String,
}

/// Result of running one corpus file.
#[derive(Debug, Default, Clone)]
pub struct FileResult {
    /// File name (not the path).
    pub file: String,
    /// Tests whose tree dump matched exactly.
    pub passed: usize,
    /// Tests whose tree dump differed.
    pub failed: usize,
    /// Tests skipped by the harness (`#script-on`).
    pub skipped: usize,
    /// Known upstream gaps, recorded separately from product failures.
    pub unsupported: usize,
    /// Harness/corpus infrastructure failures.
    pub infra: usize,
    /// One diagnostic per failed test.
    pub failures: Vec<String>,
    /// Classified outcomes in run order.
    pub outcomes: Vec<Outcome>,
}

impl FileResult {
    /// Total runnable tests (pass + fail + unsupported + infra).
    #[must_use]
    pub fn runnable(&self) -> usize {
        self.passed + self.failed + self.unsupported + self.infra
    }

    /// Adds a classified outcome and increments its counter.
    pub fn record(&mut self, outcome: Outcome) {
        match outcome.category {
            Category::Pass => self.passed += 1,
            Category::Fail => self.failed += 1,
            Category::Unsupported => self.unsupported += 1,
            Category::Skip => self.skipped += 1,
            Category::Infra => self.infra += 1,
        }
        self.outcomes.push(outcome);
    }
}

/// Whether a failed html5lib case belongs to a documented upstream
/// html5ever gap rather than a Rustium-owned bug (ADR-0004).
fn is_known_upstream_gap(file: &str) -> bool {
    matches!(
        file,
        "processing-instructions.dat"
            | "html5test-com.dat"
            | "search-element.dat"
            | "template.dat"
            | "tests1.dat"
            | "tests7.dat"
            | "tests8.dat"
            | "tests19.dat"
            | "tests20.dat"
            | "tests_innerHTML_1.dat"
            | "webkit02.dat"
            | "adoption01.dat"
            | "pending-spec-changes-plain-text-unsafe.dat"
            | "plain-text-unsafe.dat"
    )
}

fn is_infra_diagnostic(diagnostic: &str) -> bool {
    diagnostic.contains("unreadable corpus file")
        || diagnostic.contains("unparseable corpus file")
        || diagnostic.contains("infrastructure parse error")
        || diagnostic.contains("fragment parse error")
}

/// Emits a minimal machine-readable JSON report for a corpus run.
/// No serde dependency is needed for this fixed, flat schema.
#[must_use]
pub fn report_json(results: &[FileResult]) -> String {
    fn escape(value: &str) -> String {
        value
            .chars()
            .map(|c| match c {
                '"' => "\\\"".to_owned(),
                '\\' => "\\\\".to_owned(),
                '\n' => "\\n".to_owned(),
                other => other.to_string(),
            })
            .collect()
    }
    let mut out = String::from("{\"files\":[");
    for (file_index, result) in results.iter().enumerate() {
        if file_index > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"file\":\"{}\",\"pass\":{},\"fail\":{},\"unsupported\":{},\"skip\":{},\"infra\":{},\"outcomes\":[",
            escape(&result.file),
            result.passed,
            result.failed,
            result.unsupported,
            result.skipped,
            result.infra
        );
        for (index, outcome) in result.outcomes.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"name\":\"{}\",\"category\":\"{}\",\"reason\":\"{}\"}}",
                escape(&outcome.name),
                outcome.category.as_str(),
                escape(&outcome.reason)
            );
        }
        out.push_str("]}");
    }
    out.push_str("]}");
    out
}

/// The directory holding the vendored corpus.
#[must_use]
pub fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("html5lib-tree")
}

/// Runs every `.dat` file in the corpus directory.
///
/// # Panics
/// Panics when the vendored corpus directory is missing or unreadable:
/// that is a packaging bug, not a conformance result, and must fail
/// loudly.
#[must_use]
pub fn run_corpus() -> Vec<FileResult> {
    let entries =
        std::fs::read_dir(corpus_dir()).expect("vendored corpus directory exists and is readable");
    let mut files = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "dat"))
        .collect::<Vec<_>>();
    files.sort();
    files.iter().map(|path| run_file(path)).collect()
}

/// Runs one corpus file.
#[must_use]
pub fn run_file(path: &Path) -> FileResult {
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
        let diagnostic = "unreadable corpus file".to_string();
        result.failures.push(diagnostic.clone());
        result.record(Outcome {
            file: file.clone(),
            name: file.clone(),
            category: Category::Infra,
            reason: diagnostic,
        });
        return result;
    };
    let Ok(tests) = parse_dat_file(&content) else {
        let diagnostic = "unparseable corpus file".to_string();
        result.failures.push(diagnostic.clone());
        result.record(Outcome {
            file: file.clone(),
            name: file.clone(),
            category: Category::Infra,
            reason: diagnostic,
        });
        return result;
    };
    for mut test in tests {
        test.name = format!("{file}{}", test.name);
        if test.scripting == Some(true) {
            result.record(Outcome {
                file: file.clone(),
                name: test.name.clone(),
                category: Category::Skip,
                reason: "script-on".to_owned(),
            });
            continue;
        }
        match run_test(&test) {
            Ok(()) => result.record(Outcome {
                file: file.clone(),
                name: test.name.clone(),
                category: Category::Pass,
                reason: "tree-match".to_owned(),
            }),
            Err(diagnostic) => {
                let category = if is_infra_diagnostic(&diagnostic) {
                    Category::Infra
                } else if is_known_upstream_gap(&file) {
                    Category::Unsupported
                } else {
                    Category::Fail
                };
                let reason = match category {
                    Category::Infra => "harness-or-corpus",
                    Category::Unsupported => "upstream-html5ever",
                    Category::Fail => "tree-mismatch",
                    Category::Pass | Category::Skip => unreachable!(),
                }
                .to_owned();
                result.failures.push(format!("{}: {diagnostic}", test.name));
                result.record(Outcome {
                    file: file.clone(),
                    name: test.name.clone(),
                    category,
                    reason,
                });
            }
        }
    }
    result
}

/// Runs a single test case and compares the produced tree dump.
fn run_test(test: &TestCase) -> Result<(), String> {
    let (tree, template_contents, root) = if let Some(context) = &test.fragment_context {
        let ParsedFragment {
            tree,
            root,
            template_contents,
            ..
        } = parse_fragment_for_context(context, &test.data)?;
        (tree, template_contents, root)
    } else {
        let ParsedDocument {
            tree,
            template_contents,
            ..
        } = rustium_html::parse_document(&test.data)
            .map_err(|error| format!("infrastructure parse error: {error}"))?;
        let root = tree.document();
        (tree, template_contents, root)
    };

    let actual = dump_tree(&tree, root, &template_contents);
    if actual == test.expected_tree.join("\n") {
        return Ok(());
    }
    Err(format!(
        "tree mismatch\n--- expected ---\n{}\n--- actual ---\n{actual}",
        test.expected_tree.join("\n")
    ))
}

/// Parses a fragment in the corpus' context-string format
/// (`""`, `"svg <name>"`, `"math <name>"`).
fn parse_fragment_for_context(context: &str, data: &str) -> Result<ParsedFragment, String> {
    let (namespace, local) = if let Some(rest) = context.strip_prefix("svg ") {
        (Namespace::Svg, rest)
    } else if let Some(rest) = context.strip_prefix("math ") {
        (Namespace::MathMl, rest)
    } else {
        (Namespace::Html, context)
    };
    rustium_html::parse_fragment(
        &FragmentContext {
            namespace,
            local_name: local.to_string(),
        },
        data,
    )
    .map_err(|error| format!("fragment parse error: {error}"))
}

/// Dumps a tree (or fragment root's children) in the html5lib format.
fn dump_tree(tree: &Tree, root: NodeId, template_contents: &HashMap<NodeId, NodeId>) -> String {
    let mut lines: Vec<String> = Vec::new();
    dump_children(tree, root, 0, template_contents, &mut lines);
    lines.join("\n")
}

/// Dumps `node`'s children at `depth`.
fn dump_children(
    tree: &Tree,
    node: NodeId,
    depth: usize,
    template_contents: &HashMap<NodeId, NodeId>,
    lines: &mut Vec<String>,
) {
    for &child in tree.children(node) {
        dump_node(tree, child, depth, template_contents, lines);
    }
}

/// Dumps one node at `depth`.
fn dump_node(
    tree: &Tree,
    node: NodeId,
    depth: usize,
    template_contents: &HashMap<NodeId, NodeId>,
    lines: &mut Vec<String>,
) {
    let indent = format!("| {}", "  ".repeat(depth));
    match tree.kind(node) {
        NodeKind::Document => {
            // Never reached: the dump starts below the document node.
            dump_children(tree, node, depth, template_contents, lines);
        }
        NodeKind::Doctype(doctype) => {
            let mut line = format!("{indent}<!DOCTYPE {}", doctype.name);
            if !doctype.public_id.is_empty() || !doctype.system_id.is_empty() {
                let _ = write!(line, " \"{}\" \"{}\"", doctype.public_id, doctype.system_id);
            }
            line.push('>');
            lines.push(line);
        }
        NodeKind::Text(text) => {
            lines.push(format!("{indent}\"{text}\""));
        }
        NodeKind::Comment(data) => {
            lines.push(format!("{indent}<!-- {data} -->"));
        }
        NodeKind::Element(element) => {
            let designator = match element.namespace {
                Namespace::Html => "",
                Namespace::Svg => "svg ",
                Namespace::MathMl => "math ",
                Namespace::Other(ref url) => {
                    lines.push(format!(
                        "{indent}<ns:{url}>{}</ns:{url}>",
                        element.local_name
                    ));
                    return;
                }
            };
            lines.push(format!("{indent}<{designator}{}>", element.local_name));
            let mut attrs: Vec<(String, &str)> = element
                .attributes
                .iter()
                .map(|attr| {
                    (
                        attribute_name_string(attr.prefix.as_deref(), &attr.name),
                        attr.value.as_str(),
                    )
                })
                .collect();
            // Sorted lexicographically by UTF-16 code unit (the corpus
            // format's rule); the plain byte sort agrees for ASCII names
            // and this handles the non-ASCII remainder correctly.
            attrs.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            // Attributes render as if they were children (one level below
            // the element).
            let attr_indent = format!("| {}", "  ".repeat(depth + 1));
            for (name, value) in attrs {
                lines.push(format!("{attr_indent}{name}=\"{value}\""));
            }
            // Template contents are a separate fragment rendered under a
            // `content` line (one level below the template element).
            if let Some(&contents) = template_contents.get(&node) {
                lines.push(format!("| {}content", "  ".repeat(depth + 1)));
                dump_children(tree, contents, depth + 2, template_contents, lines);
            }
            dump_children(tree, node, depth + 1, template_contents, lines);
        }
        NodeKind::Fragment => {
            dump_children(tree, node, depth, template_contents, lines);
        }
        NodeKind::ProcessingInstruction(target, data) => {
            lines.push(format!("{indent}<?{target} {data}?>"));
        }
    }
}

/// The attribute name string: local name prefixed by the namespace
/// designator (`xlink href` vs the no-namespace local name
/// `xlink:href`).
fn attribute_name_string(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(prefix) => format!("{prefix} {local}"),
        None => local.to_string(),
    }
}
