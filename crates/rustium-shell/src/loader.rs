//! Subresource loading for navigation sessions (ADR-0054, P7-1).
//!
//! A [`Loader`] is created per navigation session from the effective
//! document base URL (`<base href>` if present, else the final
//! document URL; ADR-0061), the document origin and the effective
//! CSP. It
//! fetches stylesheets, classic scripts and images through
//! `rustium-network`'s `Fetcher` with the document's fetch policy
//! (third-party subresources blocked, CSP attached), wires cookies
//! through the shared profile `CookieJar`, resolves relative
//! references against the document base, and caches fetched texts
//! and decoded images by absolute URL for the session's lifetime.
//!
//! Failures are loud but per-resource: the collect functions return
//! human-readable diagnostics alongside whatever did load, and the
//! session surfaces them via `load_errors`. Nothing here executes
//! scripts or decides layout — collection returns *sources*; the
//! session executes and paints.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use rustium_css::Stylesheet;
use rustium_dom::{Namespace, NodeKind, Tree};
use rustium_layout::Size;
use rustium_security::{CspDirective, CspPolicy, FetchPolicy, Origin};
use rustium_storage::CookieJar;

/// Per-session subresource loader (see module docs).
pub(crate) struct Loader {
    base_url: String,
    origin: Origin,
    csp: CspPolicy,
    fetcher: rustium_network::Fetcher,
    jar: Arc<CookieJar>,
    text_cache: HashMap<String, String>,
    image_cache: HashMap<String, rustium_image::ImageData>,
    /// Module diagnostics collected during document assembly (ADR-0067),
    /// drained into the session's `load_errors`.
    module_errors: Vec<String>,
}

impl Loader {
    /// Builds a loader for one navigation session. The fetcher
    /// policy anchors at the document origin with third-party
    /// subresources blocked and the effective CSP attached.
    ///
    /// # Errors
    /// Returns a human-readable reason when the TLS client cannot
    /// be constructed (native roots unavailable).
    pub(crate) fn new(
        base_url: String,
        origin: Origin,
        csp: CspPolicy,
        jar: Arc<CookieJar>,
    ) -> Result<Self, String> {
        let policy = FetchPolicy::with_csp(Some(origin.clone()), true, csp.clone());
        let fetcher = rustium_network::Fetcher::new(policy).map_err(|error| error.to_string())?;
        Ok(Self {
            base_url,
            origin,
            csp,
            fetcher,
            jar,
            text_cache: HashMap::new(),
            image_cache: HashMap::new(),
            module_errors: Vec::new(),
        })
    }

    /// The shared profile cookie jar (cloned `Arc` for handing to
    /// the next navigation's loader, ADR-0056).
    #[must_use]
    pub(crate) fn jar(&self) -> Arc<CookieJar> {
        Arc::clone(&self.jar)
    }

    /// Drains module diagnostics collected during assembly (ADR-0067).
    pub(crate) fn take_module_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.module_errors)
    }

    /// Resolves `reference` against the document base URL. Only
    /// absolute http(s) results are fetchable; everything else
    /// (other schemes, malformed references) returns `None`.
    pub(crate) fn resolve(&self, reference: &str) -> Option<String> {
        Self::resolve_against(reference, &self.base_url)
    }

    /// Like [`Self::resolve`], but against an explicit base URL —
    /// used for `@import`, whose references resolve against the
    /// importing stylesheet's URL, not the document's (ADR-0062).
    pub(crate) fn resolve_against(reference: &str, base_url: &str) -> Option<String> {
        let reference = reference.trim();
        if reference.is_empty() {
            return None;
        }
        let base = url::Url::parse(base_url).ok()?;
        let joined = base.join(reference).ok()?;
        match joined.scheme() {
            "http" | "https" => Some(joined.to_string()),
            _ => None,
        }
    }

    /// Whether the effective CSP allows loading `directive` content
    /// from `absolute_url` (scheme/host sources only; `data:` URLs
    /// are handled by callers before this check).
    pub(crate) fn allows(&self, directive: CspDirective, absolute_url: &str) -> bool {
        Origin::parse(absolute_url)
            .is_ok_and(|target| self.csp.allows(directive, &self.origin, Some(&target)))
    }

    /// Fetches one absolute http(s) URL with cookies attached and
    /// stored. Redirects are followed by the fetcher; non-2xx
    /// statuses are errors (subresource bodies are not parsed).
    fn fetch(&mut self, absolute_url: &str) -> Result<rustium_network::Response, String> {
        let response = self.fetch_absolute(absolute_url, "GET", Vec::new(), None)?;
        if !(200..300).contains(&response.status) {
            return Err(format!("HTTP {} for {absolute_url}", response.status));
        }
        Ok(response)
    }

    /// Cookie-wired fetch with no status interpretation (script
    /// `fetch` sees every status, ADR-0057).
    fn fetch_absolute(
        &mut self,
        absolute_url: &str,
        method: &str,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<rustium_network::Response, String> {
        let origin = Origin::parse(absolute_url)
            .map_err(|error| format!("invalid subresource URL {absolute_url:?}: {error}"))?;
        let mut headers = headers;
        let cookies = self
            .jar
            .cookies_for(&origin, false)
            .map_err(|error| error.to_string())?;
        if !cookies.is_empty() {
            let value = cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            headers.push(("Cookie".to_owned(), value));
        }
        let request = rustium_network::Request {
            url: absolute_url.to_owned(),
            method: method.to_owned(),
            headers,
            body,
        };
        let response = self
            .fetcher
            .fetch_with_redirects(&request, rustium_network::RedirectPolicy::default())
            .map_err(|error| error.to_string())?;
        self.jar
            .store_response(&response, SystemTime::now())
            .map_err(|error| error.to_string())?;
        Ok(response)
    }

    /// Script `fetch()` backing (ADR-0057): resolves against the
    /// document base, enforces `connect-src`, then fetches with
    /// cookies. Every HTTP status is a successful result.
    pub(crate) fn fetch_for_script(
        &mut self,
        request: &rustium_webapi::FetchRequest,
    ) -> Result<rustium_webapi::FetchResponseData, String> {
        let absolute = self.resolve(&request.url).ok_or_else(|| {
            format!(
                "fetch URL {:?} cannot be resolved against {}",
                request.url, self.base_url
            )
        })?;
        if !self.allows(CspDirective::Connect, &absolute) {
            return Err(format!("blocked by CSP: connect {absolute}"));
        }
        let response = self.fetch_absolute(
            &absolute,
            &request.method,
            request.headers.clone(),
            request.body.clone(),
        )?;
        Ok(rustium_webapi::FetchResponseData {
            status: response.status,
            url: response.url,
            headers: response.headers,
            body: response.body,
        })
    }

    /// Fetches (or returns the cached) text body of an absolute URL.
    pub(crate) fn fetch_text(&mut self, absolute_url: &str) -> Result<String, String> {
        if let Some(cached) = self.text_cache.get(absolute_url) {
            return Ok(cached.clone());
        }
        let response = self.fetch(absolute_url)?;
        let text = crate::encoding::decode_text(&response.body, &response.headers);
        self.text_cache
            .insert(absolute_url.to_owned(), text.clone());
        Ok(text)
    }

    /// Fetches (or returns the cached) decoded PNG image.
    pub(crate) fn fetch_image(
        &mut self,
        absolute_url: &str,
    ) -> Result<rustium_image::ImageData, String> {
        if let Some(cached) = self.image_cache.get(absolute_url) {
            return Ok(cached.clone());
        }
        let response = self.fetch(absolute_url)?;
        let image =
            rustium_image::decode_image(&response.body).map_err(|error| error.to_string())?;
        self.image_cache
            .insert(absolute_url.to_owned(), image.clone());
        Ok(image)
    }
}

/// Maximum `@import` expansion depth; deeper imports are diagnostics.
const MAX_IMPORT_DEPTH: usize = 16;

/// Parses one stylesheet and expands its `@import`s depth-first:
/// imported sheets land before the importing sheet's own rules,
/// matching cascade order. Import references resolve against the
/// importing sheet's URL (`sheet_url`), or the document base for
/// inline `<style>` text. Media-conditioned imports that do not
/// match the screen medium at `viewport` are skipped without
/// fetching (ADR-0063). Imports cyclic along the current expansion
/// stack, and imports beyond [`MAX_IMPORT_DEPTH`], are diagnostics,
/// not fatal (ADR-0062).
fn expand_stylesheet(
    loader: &mut Loader,
    css: &str,
    sheet_url: Option<&str>,
    viewport: Size,
    stack: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Vec<Stylesheet> {
    let mut parsed = rustium_css::parse(css);
    let base = sheet_url.map_or_else(|| loader.base_url.clone(), str::to_owned);
    let mut expanded = Vec::new();
    for import in &parsed.imports {
        if let Some(media) = &import.media
            && !rustium_css::media_matches(
                media,
                rustium_css::MediaMedium::Screen,
                viewport.width,
                viewport.height,
            )
        {
            continue;
        }
        if stack.len() >= MAX_IMPORT_DEPTH {
            errors.push(format!(
                "@import {:?} exceeds depth {MAX_IMPORT_DEPTH}; skipped",
                import.url
            ));
            continue;
        }
        let Some(absolute) = Loader::resolve_against(&import.url, &base) else {
            errors.push(format!(
                "@import {:?} cannot be resolved against {base}",
                import.url
            ));
            continue;
        };
        if stack.contains(&absolute) {
            errors.push(format!("@import {absolute} is cyclic; skipped"));
            continue;
        }
        match loader.fetch_text(&absolute) {
            Ok(text) => {
                stack.push(absolute.clone());
                expanded.extend(expand_stylesheet(
                    loader,
                    &text,
                    Some(&absolute),
                    viewport,
                    stack,
                    errors,
                ));
                stack.pop();
            }
            Err(reason) => errors.push(format!("@import {absolute} failed to load: {reason}")),
        }
    }
    parsed.imports.clear();
    expanded.push(parsed);
    expanded
}

/// Collects stylesheets in document order: `<style>` text (as
/// before) interleaved with fetched `<link rel=stylesheet>` sheets
/// at their cascade positions, with `@import`s expanded (ADR-0062).
/// Failed sheets are diagnostics, not fatal. `media` attributes and
/// conditioned `@import`s are evaluated against the screen medium at
/// `viewport`; non-matching sheets are not fetched (ADR-0063).
pub(crate) fn collect_stylesheets(
    tree: &Tree,
    loader: &mut Loader,
    viewport: Size,
) -> (Vec<Stylesheet>, Vec<String>) {
    let mut sheets = Vec::new();
    let mut errors = Vec::new();
    for node in tree.descendants(tree.document()) {
        let Some(element) = tree.element(node) else {
            continue;
        };
        if element.namespace != Namespace::Html {
            continue;
        }
        match element.local_name.as_str() {
            "style" => {
                if let Some(media) = tree.attribute(node, "media")
                    && !rustium_css::media_matches(
                        media,
                        rustium_css::MediaMedium::Screen,
                        viewport.width,
                        viewport.height,
                    )
                {
                    continue;
                }
                let text: String = tree
                    .children(node)
                    .iter()
                    .filter_map(|&child| tree.text(child))
                    .collect();
                sheets.extend(expand_stylesheet(
                    loader,
                    &text,
                    None,
                    viewport,
                    &mut Vec::new(),
                    &mut errors,
                ));
            }
            "link" => {
                let is_stylesheet = tree.attribute(node, "rel").is_some_and(|rel| {
                    rel.split_whitespace()
                        .any(|token| token.eq_ignore_ascii_case("stylesheet"))
                });
                if !is_stylesheet {
                    continue;
                }
                if let Some(media) = tree.attribute(node, "media")
                    && !rustium_css::media_matches(
                        media,
                        rustium_css::MediaMedium::Screen,
                        viewport.width,
                        viewport.height,
                    )
                {
                    continue;
                }
                let Some(href) = tree.attribute(node, "href") else {
                    continue;
                };
                match loader.resolve(href) {
                    None => errors.push(format!(
                        "stylesheet {href:?} cannot be resolved against {}",
                        loader.base_url
                    )),
                    Some(absolute) => match loader.fetch_text(&absolute) {
                        Ok(css) => sheets.extend(expand_stylesheet(
                            loader,
                            &css,
                            Some(&absolute),
                            viewport,
                            &mut Vec::new(),
                            &mut errors,
                        )),
                        Err(reason) => {
                            errors.push(format!("stylesheet {absolute} failed to load: {reason}"));
                        }
                    },
                }
            }
            _ => {}
        }
    }
    (sheets, errors)
}

/// Collects classic script sources in document order: inline text
/// and fetched `<script src>` bodies interleaved. External scripts
/// are checked against `script-src` before fetching; blocked or
/// failed scripts are diagnostics and are skipped (unlike the
/// no-loader path, where any `src=` aborts the session).
///
/// `<script type="module">` elements are excluded here and executed
/// through the module path (ADR-0067): a module is an entry point by
/// its absolute URL, so it needs the loader, not a source list.
pub(crate) fn collect_scripts(tree: &Tree, loader: &mut Loader) -> (Vec<String>, Vec<String>) {
    let mut sources = Vec::new();
    let mut errors = Vec::new();
    for node in tree.descendants(tree.document()) {
        let Some(element) = tree.element(node) else {
            continue;
        };
        if element.namespace != Namespace::Html || element.local_name != "script" {
            continue;
        }
        if is_module_script(tree.attribute(node, "type")) {
            continue;
        }
        if !is_javascript_type(tree.attribute(node, "type")) {
            errors.push(format!(
                "script type {:?} is not executed by this engine",
                tree.attribute(node, "type").unwrap_or_default()
            ));
            continue;
        }
        if let Some(src) = tree.attribute(node, "src") {
            match loader.resolve(src) {
                None => errors.push(format!(
                    "script {src:?} cannot be resolved against {}",
                    loader.base_url
                )),
                Some(absolute) => {
                    if !loader.allows(CspDirective::Script, &absolute) {
                        errors.push(format!("script {absolute} blocked by CSP"));
                        continue;
                    }
                    match loader.fetch_text(&absolute) {
                        Ok(text) => sources.push(text),
                        Err(reason) => {
                            errors.push(format!("script {absolute} failed to load: {reason}"));
                        }
                    }
                }
            }
        } else {
            let text: String = tree
                .children(node)
                .iter()
                .filter_map(|&child| match tree.kind(child) {
                    NodeKind::Text(value) => Some(value.as_str()),
                    _ => None,
                })
                .collect();
            sources.push(text);
        }
    }
    (sources, errors)
}

/// Collects ES module entry points (ADR-0067) in document order:
/// absolute URLs of `<script type="module" src>`. Inline modules are
/// reported as unsupported diagnostics (they would need a synthetic
/// URL for their specifiers) instead of being silently ignored.
pub(crate) fn collect_module_entries(tree: &Tree, loader: &mut Loader) -> Vec<String> {
    let mut entries = Vec::new();
    for node in tree.descendants(tree.document()) {
        let Some(element) = tree.element(node) else {
            continue;
        };
        if element.namespace != Namespace::Html || element.local_name != "script" {
            continue;
        }
        if !is_module_script(tree.attribute(node, "type")) {
            continue;
        }
        let Some(src) = tree.attribute(node, "src") else {
            let text: String = tree
                .children(node)
                .iter()
                .filter_map(|&child| tree.text(child))
                .collect();
            if !text.trim().is_empty() {
                note_unsupported_inline_module(loader, "inline module script");
            }
            continue;
        };
        match loader.resolve(src) {
            Some(absolute) => {
                if loader.allows(CspDirective::Script, &absolute) {
                    entries.push(absolute);
                } else {
                    note_unsupported_inline_module(
                        loader,
                        &format!("module {absolute} blocked by CSP"),
                    );
                }
            }
            None => note_unsupported_inline_module(
                loader,
                &format!(
                    "module {src:?} cannot be resolved against {}",
                    loader.base_url
                ),
            ),
        }
    }
    entries
}

/// Records module diagnostics on the loader's error list (ADR-0067).
fn note_unsupported_inline_module(loader: &mut Loader, reason: &str) {
    loader.module_errors.push(reason.to_owned());
}

fn is_javascript_type(raw: Option<&str>) -> bool {
    match raw {
        None => true,
        Some(value) => {
            let mime = value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            matches!(
                mime.as_str(),
                "" | "text/javascript"
                    | "application/javascript"
                    | "text/ecmascript"
                    | "application/ecmascript"
                    | "module"
            )
        }
    }
}

/// Checks `type` for the module script kind (ADR-0067).
pub(crate) fn is_module_script(raw: Option<&str>) -> bool {
    raw.is_some_and(|value| {
        value
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("module")
    })
}

/// Extracts the specifiers of static `import`/`export … from`
/// declarations from module source text (ADR-0067). A small scanner
/// for the pre-loading walk, not a full parser: it tracks comments,
/// string and template literals, and skips dynamic `import(...)`.
pub(crate) fn module_specifiers(source: &str) -> Vec<String> {
    let mut specifiers = Vec::new();
    let bytes = source.as_bytes();
    let mut index = 0_usize;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index < bytes.len()
                    && !(bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/'))
                {
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
            }
            quote @ (b'"' | b'\'' | b'`') => {
                index += 1;
                while index < bytes.len() && bytes[index] != quote {
                    if bytes[index] == b'\\' {
                        index += 1;
                    }
                    index += 1;
                }
                index = (index + 1).min(bytes.len());
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                let word = &source[start..index];
                if (word == "import" || word == "export")
                    && let Some((specifier, next)) = scan_specifier(source, index, word == "export")
                {
                    if is_relative_specifier(&specifier) {
                        specifiers.push(specifier);
                    }
                    index = next;
                }
            }
            _ => index += 1,
        }
    }
    specifiers
}

/// Finds the quoted specifier after `start`. For `import` statements a
/// bare string is accepted (a `(` right after `import` is a dynamic
/// import, skipped); for `export` the search starts at the first
/// `from`.
fn scan_specifier(source: &str, start: usize, needs_from: bool) -> Option<(String, usize)> {
    let rest = &source[start..];
    if !needs_from && rest.trim_start().starts_with('(') {
        return None;
    }
    let quote_index = if needs_from {
        let from = rest.find("from")?;
        let after_from = &rest[from + "from".len()..];
        if !after_from.starts_with(['"', '\'', ' ']) {
            return None;
        }
        from + "from".len() + after_from.find(['"', '\''])?
    } else {
        rest.find(['"', '\''])?
    };
    let quote = rest.as_bytes()[quote_index];
    let body = &rest[quote_index + 1..];
    let end = body.as_bytes().iter().position(|&byte| byte == quote)?;
    Some((body[..end].to_owned(), start + quote_index + 1 + end + 1))
}

/// Relative (`./`, `../`) or root-relative (`/`) specifiers that the
/// host can resolve against the module's URL.
fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/')
}

/// `FetchHost` backed by a navigation session's [`Loader`]
/// (script `fetch()`, ADR-0057).
pub(crate) struct LoaderFetchHost {
    loader: Rc<std::cell::RefCell<Loader>>,
}

/// Module source provider backed by a navigation session's [`Loader`]
/// (ADR-0067): fetches a module by absolute URL, checks `script-src`,
/// and resolves its relative imports against that module's URL — the
/// same policy path as classic scripts.
pub(crate) struct LoaderModuleHost {
    loader: Rc<std::cell::RefCell<Loader>>,
}

impl LoaderModuleHost {
    pub(crate) fn new(loader: Rc<std::cell::RefCell<Loader>>) -> Self {
        Self { loader }
    }
}

impl LoaderModuleHost {
    pub(crate) fn source(&self, specifier: &str) -> Result<rustium_webapi::ModuleSource, String> {
        let mut loader = self.loader.borrow_mut();
        if !loader.allows(CspDirective::Script, specifier) {
            return Err(format!("module {specifier} blocked by CSP"));
        }
        let text = loader.fetch_text(specifier)?;
        let imports = module_specifiers(&text)
            .into_iter()
            .map(|raw| {
                let resolved = Loader::resolve_against(&raw, specifier);
                (raw, resolved)
            })
            .collect();
        Ok(rustium_webapi::ModuleSource { text, imports })
    }
}

impl LoaderFetchHost {
    pub(crate) fn new(loader: Rc<std::cell::RefCell<Loader>>) -> Self {
        Self { loader }
    }
}

impl rustium_webapi::FetchHost for LoaderFetchHost {
    fn fetch(
        &self,
        request: &rustium_webapi::FetchRequest,
    ) -> Result<rustium_webapi::FetchResponseData, String> {
        self.loader.borrow_mut().fetch_for_script(request)
    }
}

/// Layout-facing image resolver backed by a navigation session's
/// [`Loader`]: `data:` URLs decode locally, http(s) URLs resolve
/// against the document base, pass the `img-src` check, and fetch
/// through the loader (cookies + cache included).
pub(crate) struct LoaderImageResolver<'a> {
    loader: &'a std::cell::RefCell<Loader>,
}

impl<'a> LoaderImageResolver<'a> {
    pub(crate) fn new(loader: &'a std::cell::RefCell<Loader>) -> Self {
        Self { loader }
    }
}

impl rustium_layout::ImageResolver for LoaderImageResolver<'_> {
    fn resolve(&self, src: &str) -> std::result::Result<rustium_image::ImageData, String> {
        let mut loader = self.loader.borrow_mut();
        let payload = src
            .strip_prefix("data:image/png;base64,")
            .or_else(|| src.strip_prefix("data:image/jpeg;base64,"))
            .or_else(|| src.strip_prefix("data:image/gif;base64,"));
        if let Some(payload) = payload {
            if !loader.csp.allows(CspDirective::Image, &loader.origin, None) {
                return Err("blocked by CSP: image".to_owned());
            }
            let bytes = crate::decode_base64(payload)
                .map_err(|error| format!("invalid base64 data URL: {error}"))?;
            return rustium_image::decode_image(&bytes).map_err(|error| error.to_string());
        }
        let absolute = loader.resolve(src).ok_or_else(|| {
            format!(
                "image {src:?} cannot be resolved against {}",
                loader.base_url
            )
        })?;
        if !loader.allows(CspDirective::Image, &absolute) {
            return Err(format!("blocked by CSP: image {absolute}"));
        }
        loader.fetch_image(&absolute)
    }
}

#[cfg(test)]
mod tests {
    use super::module_specifiers;

    #[test]
    fn module_specifiers_scan_relative_imports_only() {
        let source = "import { a } from './a.js';\n\
            export { b } from \"/lib/b.js\";\n\
            import 'pkg';\n\
            // import { c } from './comment.js';\n\
            /* import { d } from './block.js'; */\n\
            import(\"./dynamic.js\");\n\
            const s = `import x from './template.js'`;\n";
        assert_eq!(
            module_specifiers(source),
            vec!["./a.js".to_owned(), "/lib/b.js".to_owned()]
        );
    }
}
