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

/// Errors from origin construction and policy checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// The URL scheme is not fetchable by this engine.
    UnsupportedScheme(String),
    /// The URL has no host.
    EmptyHost,
    /// Port 0 is not a valid destination.
    InvalidPort,
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedScheme(scheme) => write!(f, "unsupported URL scheme: {scheme}"),
            Self::EmptyHost => f.write_str("URL has no host"),
            Self::InvalidPort => f.write_str("invalid port 0"),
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
}

/// The outcome of a fetch policy check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchDecision {
    /// The request may proceed.
    Allow,
    /// The request is denied; no DNS or socket operation may happen.
    Deny(DenyReason),
}

/// Fetch policy enforcement point (PEP). Construction is explicit: a
/// fetcher cannot accidentally get a permissive default.
#[derive(Debug, Clone)]
pub struct FetchPolicy {
    top_level: Option<Origin>,
    block_third_party: bool,
}

impl FetchPolicy {
    /// Creates a policy that allows any explicit `http`/`https` fetch
    /// but blocks third-party requests when a top-level origin is set.
    #[must_use]
    pub const fn new(top_level: Option<Origin>, block_third_party: bool) -> Self {
        Self {
            top_level,
            block_third_party,
        }
    }

    /// Checks `target`, returning a decision *before* any network I/O.
    #[must_use]
    pub fn check(&self, target: &Origin) -> FetchDecision {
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
}
