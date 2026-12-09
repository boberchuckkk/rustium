//! `rustium-test-browser` — a minimal diagnostic binary.
//!
//! Not a real browser: this binary exists to exercise the engine as an
//! application would (load a local file through the engine facade and
//! dump rendering artifacts to disk). The future real browser UI is a
//! separate application outside the engine.

use rustium_layout::Size;
use rustium_shell::render_page;

mod window;

#[allow(clippy::too_many_lines)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            let info = rustium_shell::engine_info();
            println!("{} {}", env!("CARGO_PKG_NAME"), info.version);
        }
        Some("info") => {
            println!("{} — Phase 7 pipeline", rustium_shell::engine_info());
            println!();
            println!("Pipeline: HTML -> DOM -> CSS -> style -> layout -> display list ->");
            println!(
                "paint (software raster / GPU compositor), with inline JS and explicit fetch."
            );
            println!("This is a diagnostic binary; no browser UI is planned for this crate.");
        }
        Some("render") => {
            let (input, output) = match (args.get(1), args.get(2)) {
                (Some(input), Some(output)) => (input.clone(), output.clone()),
                _ => usage_exit(),
            };
            let width: f32 = args
                .get(3)
                .map_or("400", String::as_str)
                .parse()
                .unwrap_or_else(|_| exit_with("width must be a number"));
            let height: f32 = args
                .get(4)
                .map_or("300", String::as_str)
                .parse()
                .unwrap_or_else(|_| exit_with("height must be a number"));
            if let Err(message) = render_to_file(&input, &output, width, height) {
                exit_with(&message);
            }
        }
        Some("script") => {
            let (input, output) = match (args.get(1), args.get(2)) {
                (Some(input), Some(output)) => (input.clone(), output.clone()),
                _ => usage_exit(),
            };
            let width: f32 = args
                .get(3)
                .map_or("400", String::as_str)
                .parse()
                .unwrap_or_else(|_| exit_with("width must be a number"));
            let height: f32 = args
                .get(4)
                .map_or("300", String::as_str)
                .parse()
                .unwrap_or_else(|_| exit_with("height must be a number"));
            if let Err(message) = render_scripted_to_file(&input, &output, width, height) {
                exit_with(&message);
            }
        }
        Some("fetch") => {
            let url = match args.get(1) {
                Some(url) => url.clone(),
                None => usage_exit(),
            };
            // Explicit CLI invocation only: no navigation, no auto-fetch.
            let fetcher =
                rustium_network::Fetcher::new(rustium_security::FetchPolicy::new(None, false))
                    .unwrap_or_else(|err| exit_with(&err.to_string()));
            let response = fetcher
                .fetch_url(&url)
                .unwrap_or_else(|err| exit_with(&err.to_string()));
            println!(
                "{} {} ({} bytes, from cache: {})",
                response.url,
                response.status,
                response.body.len(),
                response.from_cache
            );
            if let Some(output) = args.get(2) {
                std::fs::write(output, &response.body)
                    .unwrap_or_else(|err| exit_with(&format!("writing {output}: {err}")));
            } else {
                let _ = std::io::Write::write_all(&mut std::io::stdout(), &response.body);
            }
        }
        Some("a11y") => {
            let input = match args.get(1) {
                Some(input) => input.clone(),
                None => usage_exit(),
            };
            let html = std::fs::read_to_string(&input)
                .map_err(|err| format!("reading {input}: {err}"))
                .unwrap_or_else(|err| exit_with(&err));
            let page = render_page(
                &html,
                Size {
                    width: 800.0,
                    height: 600.0,
                },
            )
            .map_err(|err| format!("rendering: {err}"))
            .unwrap_or_else(|err| exit_with(&err));
            let parsed = rustium_html::parse_document(&html).expect("parse");
            let sheets = rustium_html::stylesheets_from_document(&parsed);
            let styles = rustium_style::recalc(&parsed.tree, &sheets);
            let tree = rustium_layout::a11y::build_accessibility_tree(
                &parsed.tree,
                &styles,
                &page.display_list,
            );
            for node in &tree.nodes {
                println!(
                    "{} level={} name={:?} bounds=({:.0},{:.0},{:.0},{:.0}) children={}",
                    node.role.as_str(),
                    node.level,
                    node.name,
                    node.bounds.x,
                    node.bounds.y,
                    node.bounds.w,
                    node.bounds.h,
                    node.children.len()
                );
            }
        }
        Some("hit-test") => {
            let (input, point) = match (args.get(1), args.get(2), args.get(3)) {
                (Some(input), Some(x), Some(y)) => {
                    let x: f32 = x
                        .parse()
                        .unwrap_or_else(|_| exit_with("x must be a number"));
                    let y: f32 = y
                        .parse()
                        .unwrap_or_else(|_| exit_with("y must be a number"));
                    (input.clone(), (x, y))
                }
                _ => usage_exit(),
            };
            let html = std::fs::read_to_string(&input)
                .map_err(|err| format!("reading {input}: {err}"))
                .unwrap_or_else(|err| exit_with(&err));
            let page = render_page(
                &html,
                Size {
                    width: 800.0,
                    height: 600.0,
                },
            )
            .map_err(|err| format!("rendering: {err}"))
            .unwrap_or_else(|err| exit_with(&err));
            match page.display_list.hits.hit(point.0, point.1) {
                Some(_node) => println!("hit at ({}, {}): painted element", point.0, point.1),
                None => println!("hit at ({}, {}): none", point.0, point.1),
            }
        }
        Some("wasm") => {
            let path = match args.get(1) {
                Some(path) => path.clone(),
                None => usage_exit(),
            };
            let name = args.get(2).map_or("add", String::as_str);
            let numbers: Result<Vec<i32>, String> = args
                .iter()
                .skip(3)
                .map(|value| {
                    value
                        .parse::<i32>()
                        .map_err(|_| format!("argument must be an i32: {value}"))
                })
                .collect();
            let numbers = numbers.unwrap_or_else(|err| exit_with(&err));
            let wat = std::fs::read_to_string(&path)
                .map_err(|err| format!("reading {path}: {err}"))
                .unwrap_or_else(|err| exit_with(&err));
            let mut module = rustium_wasm::WasmModule::new(wat.as_bytes())
                .unwrap_or_else(|err| exit_with(&err.to_string()));
            let values: Vec<rustium_wasm::WasmValue> = numbers
                .into_iter()
                .map(rustium_wasm::WasmValue::I32)
                .collect();
            match module.call(name, &values) {
                Ok(result) => println!("{name}({values:?}) = {result:?}"),
                Err(err) => exit_with(&err.to_string()),
            }
        }
        Some("window") => {
            let (input, width, height) = match (args.get(1), args.get(2), args.get(3)) {
                (Some(input), width, height) => {
                    let width: f32 = width
                        .map_or("800", String::as_str)
                        .parse()
                        .unwrap_or_else(|_| exit_with("width must be a number"));
                    let height: f32 = height
                        .map_or("600", String::as_str)
                        .parse()
                        .unwrap_or_else(|_| exit_with("height must be a number"));
                    (input.clone(), width, height)
                }
                _ => usage_exit(),
            };
            if let Err(message) = window::run(&input, width, height) {
                exit_with(&message);
            }
        }
        _ => usage_exit(),
    }
}

/// Loads an HTML file and writes the rendered PNG.
///
/// # Errors
/// Returns the failure message for display.
fn render_to_file(input: &str, output: &str, width: f32, height: f32) -> Result<(), String> {
    let html = std::fs::read_to_string(input).map_err(|err| format!("reading {input}: {err}"))?;
    let page =
        render_page(&html, Size { width, height }).map_err(|err| format!("rendering: {err}"))?;
    std::fs::write(output, &page.png).map_err(|err| format!("writing {output}: {err}"))?;
    println!(
        "{} -> {} ({}x{})",
        input, output, page.canvas.width, page.canvas.height
    );
    if !page.parse_errors.is_empty() {
        println!(
            "{} parse errors reported (recovered per spec):",
            page.parse_errors.len()
        );
        for error in &page.parse_errors {
            println!("  - {error}");
        }
    }
    Ok(())
}

/// Loads an HTML file, runs its inline scripts and writes the PNG.
///
/// # Errors
/// Returns the failure message for display.
fn render_scripted_to_file(
    input: &str,
    output: &str,
    width: f32,
    height: f32,
) -> Result<(), String> {
    let html = std::fs::read_to_string(input).map_err(|err| format!("reading {input}: {err}"))?;
    let parsed = rustium_html::parse_document(&html).map_err(|err| err.to_string())?;
    let csp = {
        // Reuse the shell's CSP parse by extracting the meta value
        // through the same public policy type.
        let mut policy = rustium_security::CspPolicy::default();
        for node in parsed.tree.descendants(parsed.tree.document()) {
            if parsed
                .tree
                .element(node)
                .is_some_and(|e| e.local_name == "meta")
                && parsed
                    .tree
                    .attribute(node, "http-equiv")
                    .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
            {
                policy = rustium_security::CspPolicy::from_meta(
                    parsed.tree.attribute(node, "content").unwrap_or_default(),
                );
                break;
            }
        }
        policy
    };
    let resolver = rustium_shell::LocalImageResolver {
        base_dir: std::path::Path::new(input)
            .parent()
            .map(std::path::Path::to_path_buf),
        csp,
        document: rustium_security::Origin::parse("http://localhost")
            .expect("valid diagnostic origin"),
    };
    let result = rustium_shell::render_page_with_images(&html, Size { width, height }, &resolver)
        .map_err(|err| format!("rendering: {err}"))?;
    let page = result.page;
    std::fs::write(output, &page.png).map_err(|err| format!("writing {output}: {err}"))?;
    println!(
        "{} -> {} ({}x{}) via scripts + images",
        input, output, page.canvas.width, page.canvas.height
    );
    for error in &page.script_errors {
        println!("  script error: {error}");
    }
    for error in &result.image_errors {
        println!("  image error {}: {}", error.src, error.reason);
    }
    Ok(())
}

fn usage_exit() -> ! {
    println!("usage:");
    println!("  rustium-test-browser info");
    println!("  rustium-test-browser --version");
    println!("  rustium-test-browser render <input.html> <output.png> [width] [height]");
    println!("  rustium-test-browser a11y <input.html>");
    println!("  rustium-test-browser hit-test <input.html> <x> <y>");
    println!("  rustium-test-browser script <input.html> <output.png> [width] [height]");
    println!("  rustium-test-browser wasm <module.wat> [export] [i32 args...]");
    println!("  rustium-test-browser window <input.html> [width] [height]");
    println!("  rustium-test-browser fetch <http(s)://url> [output-file]");
    std::process::exit(2);
}

fn exit_with(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}
