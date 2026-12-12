//! `rustium-security` — the origin model and policy enforcement points
//! (Phase 7, ADR-0013).
//!
//! This crate owns the single definition of an origin and the fetch
//! policy consulted before any network access. It depends only on
//! `rustium-core`: URL parsing belongs to `rustium-network`, which
//! passes validated components here.

use std::fmt;

/// The version of the `rustium-security` crate (workspace lockstep).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A web origin: scheme, lowercase host and effective port.
///
/// No public suffix list is used: "same site" is conservatively
/// approximated as scheme + exact host equality (documented limitation;
/// Phase 8 owns the full origin/CSP policy).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    /// Builds an origin from already-parsed URL components.
    ///
    /// `port` is the effective port (`None` in a URL means 80 for http,
    /// 443 for https). Only `http`/`https` origins are representable;
    /// other schemes are rejected loudly.
    ///
    /// # Errors
    /// Returns [`PolicyError`] for an unsupported scheme, empty host or
    /// port 0.
    pub fn new(scheme: &str, host: &str, port: u16) -> Result<Self, PolicyError> {
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(PolicyError::UnsupportedScheme(scheme));
        }
        let host = host.trim().to_ascii_lowercase();
        if host.is_empty() {
            return Err(PolicyError::EmptyHost);
        }
        if port == 0 {
            return Err(PolicyError::InvalidPort);
        }
        Ok(Self { scheme, host, port })
    }

    /// Parses an absolute URL into an origin. This is the single
    /// URL→origin conversion used by every boundary in the engine.
    ///
    /// # Errors
    /// Returns [`PolicyError`] for a malformed URL or unsupported
    /// scheme/host/port.
    pub fn parse(url: &str) -> Result<Self, PolicyError> {
        let parsed =
            url::Url::parse(url).map_err(|error| PolicyError::InvalidUrl(error.to_string()))?;
        let host = parsed.host_str().ok_or(PolicyError::EmptyHost)?;
        let port = parsed
            .port_or_known_default()
            .ok_or(PolicyError::InvalidPort)?;
        Self::new(parsed.scheme(), host, port)
    }

    /// Returns the scheme (`http` or `https`).
    #[must_use]
    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// Returns the lowercase host.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Returns the effective port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Same-origin comparison per the web definition (scheme, host,
    /// port).
    #[must_use]
    pub fn same_origin(&self, other: &Self) -> bool {
        self == other
    }

    /// Conservative same-site check: equal schemes and exact host
    /// equality. No public suffix list is available yet, so
    /// `a.example.com` and `b.example.com` are *different* sites here.
    #[must_use]
    pub fn same_site(&self, other: &Self) -> bool {
        self.scheme == other.scheme && self.host == other.host
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let default_port = (self.scheme == "http" && self.port == 80)
            || (self.scheme == "https" && self.port == 443);
        if default_port {
            write!(f, "{}://{}", self.scheme, self.host)
        } else {
            write!(f, "{}://{}:{}", self.scheme, self.host, self.port)
        }
    }
}

/// The storage partition key of one browsing context (ADR-0036).
///
/// Storage is partitioned by the document's origin: two documents with
/// different origins never see each other's cache entries or cookies.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StoragePartition {
    origin: Origin,
}

impl StoragePartition {
    /// Creates a partition for `origin`.
    #[must_use]
    pub fn new(origin: Origin) -> Self {
        Self { origin }
    }

    /// Creates a partition for a borrowed origin.
    #[must_use]
    pub fn for_document(origin: &Origin) -> Self {
        Self {
            origin: origin.clone(),
        }
    }

    /// Returns the partition's origin.
    #[must_use]
    pub const fn origin(&self) -> &Origin {
        &self.origin
    }
}

impl fmt::Display for StoragePartition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "partition:{}", self.origin)
    }
}

/// Errors from origin construction and policy checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// The URL scheme is not fetchable by this engine.
    UnsupportedScheme(String),
    /// The URL has no host.
    EmptyHost,
    /// Port 0 is not a valid destination.
    InvalidPort,
    /// The URL could not be parsed.
    InvalidUrl(String),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedScheme(scheme) => write!(f, "unsupported URL scheme: {scheme}"),
            Self::EmptyHost => f.write_str("URL has no host"),
            Self::InvalidPort => f.write_str("invalid port 0"),
            Self::InvalidUrl(message) => write!(f, "invalid URL: {message}"),
        }
    }
}

impl std::error::Error for PolicyError {}

/// Why a fetch was denied. Kept distinct from transport errors so a
/// caller can report privacy decisions precisely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// The page's top-level origin is not the target's site.
    ThirdParty,
    /// No top-level origin is configured and the caller requires one.
    NoTopLevelOrigin,
    /// The document's CSP forbids this request.
    Csp,
}

/// The outcome of a fetch policy check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchDecision {
    /// The request may proceed.
    Allow,
    /// The request is denied; no DNS or socket operation may happen.
    Deny(DenyReason),
}

/// One CSP source expression. Expressions we do not understand are
/// represented explicitly and never match (fail closed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CspSource {
    /// `'none'` — nothing matches.
    None,
    /// `'self'` — the document's own origin.
    SelfOrigin,
    /// `*` — any origin.
    Wildcard,
    /// `http:` / `https:` — a scheme source.
    Scheme(String),
    /// A full origin (`https://example.com`).
    Origin(Origin),
    /// An unsupported expression; deliberately never matches.
    Unsupported(String),
}

impl CspSource {
    fn parse(value: &str) -> Self {
        match value {
            "'none'" => Self::None,
            "'self'" => Self::SelfOrigin,
            "*" => Self::Wildcard,
            value if value.ends_with(':') => {
                Self::Scheme(value.trim_end_matches(':').to_ascii_lowercase())
            }
            value => Origin::parse(value)
                .map_or_else(|_| Self::Unsupported(value.to_owned()), Self::Origin),
        }
    }
}

/// Intersects two CSP source lists. `None` means "directive absent";
/// an empty or `'none'` list denies everything. Intersection is
/// deliberately conservative: a source is kept only when the other
/// list names the same expression.
fn intersect_sources(
    left: Option<&[CspSource]>,
    right: Option<&[CspSource]>,
) -> Option<Vec<CspSource>> {
    match (left, right) {
        (None, None) => None,
        (Some(sources), None) | (None, Some(sources)) => Some(sources.to_vec()),
        (Some(left), Some(right)) => {
            let denies_all = left.is_empty()
                || right.is_empty()
                || left.iter().any(|source| matches!(source, CspSource::None))
                || right.iter().any(|source| matches!(source, CspSource::None));
            if denies_all {
                return Some(vec![CspSource::None]);
            }
            let shared: Vec<CspSource> = left
                .iter()
                .filter(|source| right.contains(source))
                .cloned()
                .collect();
            if shared.is_empty() {
                Some(vec![CspSource::None])
            } else {
                Some(shared)
            }
        }
    }
}

/// The CSP directive a check belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CspDirective {
    /// Script execution (`script-src`, falling back to `default-src`).
    Script,
    /// Network requests (`connect-src`, falling back to `default-src`).
    Connect,
    /// Image sources (`img-src`, falling back to `default-src`).
    Image,
}

/// A deliberately small Content Security Policy implementation.
///
/// Supported directives: `default-src`, `script-src`, `connect-src`,
/// `img-src`. Supported expressions: `'none'`, `'self'`, `*`,
/// `http:`/`https:` and explicit origins. Unknown expressions deny
/// (fail closed). A policy with no directives allows everything
/// (no CSP present). Header values are parsed by [`Self::from_headers`]
/// and intersected with meta policies by the document security layer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CspPolicy {
    default: Option<Vec<CspSource>>,
    script: Option<Vec<CspSource>>,
    connect: Option<Vec<CspSource>>,
    image: Option<Vec<CspSource>>,
}

impl CspPolicy {
    /// Parses a `<meta http-equiv="Content-Security-Policy">` content
    /// value. Duplicate directives use the first occurrence; an empty
    /// directive list denies that directive (fail closed).
    #[must_use]
    pub fn from_meta(content: &str) -> Self {
        let mut policy = Self::default();
        for directive in content.split(';') {
            let mut tokens = directive.split_whitespace();
            let Some(name) = tokens.next() else {
                continue;
            };
            let sources: Vec<CspSource> = tokens.map(CspSource::parse).collect();
            match name.to_ascii_lowercase().as_str() {
                "default-src" if policy.default.is_none() => policy.default = Some(sources),
                "script-src" if policy.script.is_none() => policy.script = Some(sources),
                "connect-src" if policy.connect.is_none() => policy.connect = Some(sources),
                "img-src" if policy.image.is_none() => policy.image = Some(sources),
                _ => {}
            }
        }
        policy
    }

    /// Parses one or more `Content-Security-Policy` response header
    /// values. Multiple headers are intersected: a source is allowed only
    /// when every header that mentions the directive allows it (ADR-0033).
    #[must_use]
    pub fn from_headers<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        let mut policy = Self::default();
        for value in values {
            policy = policy.intersect(&Self::from_meta(value));
        }
        policy
    }

    /// Intersects two policies. When only one policy mentions a
    /// directive, that directive is inherited; when both mention it, the
    /// allow-lists are intersected. Unknown expressions still fail closed.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        Self {
            default: intersect_sources(self.default.as_deref(), other.default.as_deref()),
            script: intersect_sources(self.script.as_deref(), other.script.as_deref()),
            connect: intersect_sources(self.connect.as_deref(), other.connect.as_deref()),
            image: intersect_sources(self.image.as_deref(), other.image.as_deref()),
        }
    }

    fn list(&self, directive: CspDirective) -> Option<&[CspSource]> {
        match directive {
            CspDirective::Script => self.script.as_deref().or(self.default.as_deref()),
            CspDirective::Connect => self.connect.as_deref().or(self.default.as_deref()),
            CspDirective::Image => self.image.as_deref().or(self.default.as_deref()),
        }
    }

    /// Checks an operation against `directive`. `target` is `None`
    /// for inline script execution.
    #[must_use]
    pub fn allows(
        &self,
        directive: CspDirective,
        document: &Origin,
        target: Option<&Origin>,
    ) -> bool {
        let Some(list) = self.list(directive) else {
            return true; // no CSP for this directive
        };
        if list.iter().any(|source| matches!(source, CspSource::None)) {
            return false;
        }
        list.iter().any(|source| match source {
            CspSource::None | CspSource::Unsupported(_) => false,
            CspSource::SelfOrigin => target.is_none_or(|target| document.same_origin(target)),
            CspSource::Wildcard => true,
            CspSource::Scheme(scheme) => target.is_some_and(|target| target.scheme() == scheme),
            CspSource::Origin(origin) => target.is_some_and(|target| target.same_origin(origin)),
        })
    }

    /// Whether inline scripts are allowed by `script-src`.
    #[must_use]
    pub fn allows_inline_script(&self, document: &Origin) -> bool {
        self.allows(CspDirective::Script, document, None)
    }
}

/// Fetch policy enforcement point (PEP). Construction is explicit: a
/// fetcher cannot accidentally get a permissive default.
#[derive(Debug, Clone)]
pub struct FetchPolicy {
    top_level: Option<Origin>,
    block_third_party: bool,
    csp: CspPolicy,
}

impl FetchPolicy {
    /// Creates a policy that allows any explicit `http`/`https` fetch
    /// but blocks third-party requests when a top-level origin is set.
    #[must_use]
    pub fn new(top_level: Option<Origin>, block_third_party: bool) -> Self {
        Self {
            top_level,
            block_third_party,
            csp: CspPolicy::default(),
        }
    }

    /// Attaches a document CSP. `connect-src`/`default-src` are then
    /// enforced at the fetch PEP before any I/O.
    #[must_use]
    pub const fn with_csp(
        top_level: Option<Origin>,
        block_third_party: bool,
        csp: CspPolicy,
    ) -> Self {
        Self {
            top_level,
            block_third_party,
            csp,
        }
    }

    /// Checks a redirect target. Like [`Self::check`], but when
    /// third-party blocking is enabled it requires the **same origin**
    /// (scheme, host and port) instead of the looser same-site rule.
    /// A redirect must not move a request to another origin even if the
    /// host name is unchanged (ADR-0034).
    #[must_use]
    pub fn allows_redirect(&self, target: &Origin) -> FetchDecision {
        let decision = self.check(target);
        if decision != FetchDecision::Allow {
            return decision;
        }
        if self.block_third_party
            && let Some(top) = &self.top_level
            && !top.same_origin(target)
        {
            return FetchDecision::Deny(DenyReason::ThirdParty);
        }
        decision
    }

    /// Checks `target`, returning a decision *before* any network I/O.
    #[must_use]
    pub fn check(&self, target: &Origin) -> FetchDecision {
        if let Some(top) = &self.top_level
            && !self.csp.allows(CspDirective::Connect, top, Some(target))
        {
            return FetchDecision::Deny(DenyReason::Csp);
        }
        if self.top_level.is_none() && self.csp != CspPolicy::default() {
            return FetchDecision::Deny(DenyReason::Csp);
        }
        if !self.block_third_party {
            return FetchDecision::Allow;
        }
        match &self.top_level {
            None => FetchDecision::Deny(DenyReason::NoTopLevelOrigin),
            Some(top) if top.same_site(target) => FetchDecision::Allow,
            Some(_) => FetchDecision::Deny(DenyReason::ThirdParty),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(scheme: &str, host: &str, port: u16) -> Origin {
        Origin::new(scheme, host, port).expect("valid origin")
    }

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn csp_inline_script_is_fail_closed() {
        let document = origin("http", "localhost", 8080);
        let none = CspPolicy::from_meta("script-src 'none'");
        assert!(!none.allows_inline_script(&document));
        let self_policy = CspPolicy::from_meta("script-src 'self'");
        assert!(self_policy.allows_inline_script(&document));
        let unknown = CspPolicy::from_meta("script-src 'nonce-abc'");
        assert!(!unknown.allows_inline_script(&document));
        // default-src is the fallback for undeclared directives.
        let default_none = CspPolicy::from_meta("default-src 'none'");
        assert!(!default_none.allows_inline_script(&document));
    }

    #[test]
    fn csp_connect_and_fetch_policy_integrate() {
        let document = origin("https", "app.example", 443);
        let csp = CspPolicy::from_meta("connect-src 'self'");
        let policy = FetchPolicy::with_csp(Some(document), true, csp);
        assert_eq!(
            policy.check(&Origin::parse("https://app.example/api").unwrap()),
            FetchDecision::Allow
        );
        assert_eq!(
            policy.check(&Origin::parse("https://third.example/api").unwrap()),
            FetchDecision::Deny(DenyReason::Csp)
        );
    }

    #[test]
    fn origin_parse_normalizes_urls() {
        let origin = Origin::parse("HTTP://Example.COM:8080/x?y=1").expect("parse");
        assert_eq!(origin.to_string(), "http://example.com:8080");
        assert!(Origin::parse("file:///x").is_err());
    }

    #[test]
    fn origin_normalizes_host_and_default_ports() {
        let a = origin("HTTPS", "Example.COM", 443);
        assert_eq!(a.host(), "example.com");
        assert_eq!(a.to_string(), "https://example.com");
        let b = origin("https", "example.com", 8443);
        assert_eq!(b.to_string(), "https://example.com:8443");
        assert!(!a.same_origin(&b));
    }

    #[test]
    fn same_site_is_conservative_without_psl() {
        let a = origin("https", "a.example.com", 443);
        let b = origin("https", "b.example.com", 443);
        assert!(!a.same_site(&b));
        assert!(a.same_site(&origin("https", "a.example.com", 443)));
    }

    #[test]
    fn unsupported_schemes_are_rejected() {
        assert!(Origin::new("file", "x", 80).is_err());
        assert!(Origin::new("http", "", 80).is_err());
        assert!(Origin::new("http", "x", 0).is_err());
    }

    #[test]
    fn third_party_requests_are_denied_before_network() {
        let top = origin("http", "localhost", 8080);
        let policy = FetchPolicy::new(Some(top), true);
        assert_eq!(
            policy.check(&origin("http", "localhost", 8080)),
            FetchDecision::Allow
        );
        assert_eq!(
            policy.check(&origin("http", "tracker.example", 80)),
            FetchDecision::Deny(DenyReason::ThirdParty)
        );
    }

    #[test]
    fn redirects_require_exact_origin_when_blocking_third_parties() {
        let top = origin("http", "localhost", 8080);
        let policy = FetchPolicy::new(Some(top), true);
        assert_eq!(
            policy.check(&origin("http", "localhost", 9090)),
            FetchDecision::Allow,
            "same-site traffic is still allowed outside redirects"
        );
        assert_eq!(
            policy.allows_redirect(&origin("http", "localhost", 9090)),
            FetchDecision::Deny(DenyReason::ThirdParty)
        );
        assert_eq!(
            policy.allows_redirect(&origin("http", "localhost", 8080)),
            FetchDecision::Allow
        );
    }

    #[test]
    fn strict_policy_denies_without_top_level_origin() {
        let policy = FetchPolicy::new(None, true);
        assert_eq!(
            policy.check(&origin("http", "localhost", 80)),
            FetchDecision::Deny(DenyReason::NoTopLevelOrigin)
        );
        let permissive = FetchPolicy::new(None, false);
        assert_eq!(
            permissive.check(&origin("http", "localhost", 80)),
            FetchDecision::Allow
        );
    }

    #[test]
    fn response_header_csp_is_parsed_fail_closed() {
        let document = origin("https", "app.example", 443);
        let headers = CspPolicy::from_headers(["script-src 'none'"]);
        assert!(!headers.allows_inline_script(&document));
        let images = CspPolicy::from_headers(["img-src 'self'"]);
        assert!(images.allows(
            CspDirective::Image,
            &document,
            Some(&origin("https", "app.example", 443))
        ));
        assert!(!images.allows(
            CspDirective::Image,
            &document,
            Some(&origin("https", "other.example", 443))
        ));
        // Multiple headers intersect; disjoint allow-lists deny.
        let disjoint =
            CspPolicy::from_headers(["script-src 'self'", "script-src https://a.example"]);
        assert!(!disjoint.allows_inline_script(&document));
    }

    #[test]
    fn meta_and_header_policies_intersect() {
        let document = origin("https", "app.example", 443);
        let meta = CspPolicy::from_meta("script-src 'self'; connect-src 'self'");
        let header = CspPolicy::from_headers(["script-src 'none'"]);
        let combined = meta.intersect(&header);
        assert!(!combined.allows_inline_script(&document));
        // connect-src is only present in the meta policy and is inherited.
        assert!(combined.allows(
            CspDirective::Connect,
            &document,
            Some(&origin("https", "app.example", 443))
        ));
    }
}
