//! `rustium-network` — resource loading (Phase 7, ADR-0013).
//!
//! A synchronous fetch facade over `hyper`/`tokio`: no async type
//! escapes into engine crates. Every fetch consults the
//! [`rustium_security::FetchPolicy`] enforcement point **before** any
//! socket or DNS operation; cached responses are supplied only through
//! an explicitly attached [`CacheStore`]. No background or speculative
//! requests exist.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use rustium_core::Error;
use rustium_security::{DenyReason, FetchDecision, FetchPolicy, Origin, PolicyError};

/// The version of the `rustium-network` crate (workspace lockstep).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Per-request timeout. A hung server cannot stall the engine forever.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// A fetch request. GET and POST are implemented (P7-3); other
/// methods fail loudly with `NotImplemented`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Absolute URL (only `http`/`https` are fetchable).
    pub url: String,
    /// HTTP method (`GET` or `POST`).
    pub method: String,
    /// Request headers (name/value pairs, in order).
    pub headers: Vec<(String, String)>,
    /// Request body bytes (`POST` only; `None` sends an empty body).
    pub body: Option<Vec<u8>>,
}

impl Request {
    /// Creates a GET request for `url` with no extra headers.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: "GET".to_owned(),
            headers: Vec::new(),
            body: None,
        }
    }

    /// Creates a POST request for `url` with a body and content type.
    #[must_use]
    pub fn post(url: impl Into<String>, body: Vec<u8>, content_type: &str) -> Self {
        Self {
            url: url.into(),
            method: "POST".to_owned(),
            headers: vec![("Content-Type".to_owned(), content_type.to_owned())],
            body: Some(body),
        }
    }
}

/// Engine-neutral cancellation handle for one or more fetches (ADR-0035).
///
/// Cloning shares the same flag; cancellation is idempotent. No Tokio,
/// hyper or other async type crosses this boundary.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// Creates an uncancelled token.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests cancellation of every fetch using this token.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Whether cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Policy for opt-in redirect following (ADR-0034).
///
/// Each hop is treated as a fresh request: the URL is policy-checked
/// again and no headers from the original request are forwarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedirectPolicy {
    max_hops: u8,
}

impl Default for RedirectPolicy {
    fn default() -> Self {
        Self { max_hops: 5 }
    }
}

impl RedirectPolicy {
    /// Creates a policy allowing at most `max_hops` redirect hops.
    #[must_use]
    pub const fn new(max_hops: u8) -> Self {
        Self { max_hops }
    }

    /// Maximum number of followed redirects.
    #[must_use]
    pub const fn max_hops(&self) -> u8 {
        self.max_hops
    }
}

/// A fetched response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// Final URL (the request URL; redirects are not implemented).
    pub url: String,
    /// HTTP status code.
    pub status: u16,
    /// Response headers (name/value pairs, in order).
    pub headers: Vec<(String, String)>,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// Whether this response came from the attached cache.
    pub from_cache: bool,
}

impl Response {
    /// Returns the first value of a header (case-insensitive).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A cacheable response snapshot. `stored_at` is supplied by the caller
/// so freshness is computed against the fetcher's clock, not the
/// store's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedResponse {
    /// The cached HTTP status.
    pub status: u16,
    /// The cached headers.
    pub headers: Vec<(String, String)>,
    /// The cached body.
    pub body: Vec<u8>,
    /// When the response was stored.
    pub stored_at: SystemTime,
}

impl CachedResponse {
    /// Returns true while `Cache-Control: max-age=N` still applies.
    /// Responses without a max-age are considered stale immediately:
    /// an explicit revalidation policy is safer than silently serving
    /// an unbounded-stale resource.
    #[must_use]
    pub fn is_fresh(&self, now: SystemTime) -> bool {
        match cache_lifetime(&self.headers) {
            Some(lifetime) => now.duration_since(self.stored_at).unwrap_or_default() < lifetime,
            None => false,
        }
    }
}

/// Parses the simple `Cache-Control: max-age=N` form. `no-store` and
/// missing/unsupported directives produce `None` (do not cache).
#[must_use]
pub fn cache_lifetime(headers: &[(String, String)]) -> Option<Duration> {
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("cache-control") {
            let lower = value.to_ascii_lowercase();
            if lower.contains("no-store") {
                return None;
            }
            for directive in lower.split(',') {
                if let Some(seconds) = directive.trim().strip_prefix("max-age=")
                    && let Ok(seconds) = seconds.trim().parse::<u64>()
                {
                    return Some(Duration::from_secs(seconds));
                }
            }
            return None;
        }
    }
    None
}

/// Hook implemented by `rustium-storage::HttpCache`. The fetcher calls
/// it only when a store was explicitly attached.
pub trait CacheStore {
    /// Looks up a cached response by URL key.
    fn get(&self, key: &str, now: SystemTime) -> Option<CachedResponse>;
    /// Stores a response under `key`, if its headers permit caching.
    fn put(&self, key: &str, response: CachedResponse, now: SystemTime);
}

/// Failures specific to the fetch pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The policy denied the request before any I/O.
    Denied(DenyReason),
    /// URL parsing or origin construction failed.
    InvalidUrl(String),
    /// A transport/HTTP error from hyper.
    Transport(String),
    /// A method or feature not implemented in Phase 7.
    Unsupported(String),
    /// A redirect chain exceeded the configured hop limit.
    RedirectLimit(u8),
    /// A 3xx response did not carry a `Location` header.
    RedirectWithoutLocation,
    /// A `Location` value could not be resolved to a fetchable URL.
    InvalidRedirectLocation(String),
    /// The caller cancelled the request before it completed.
    Cancelled,
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(reason) => write!(f, "fetch denied by policy: {reason:?}"),
            Self::InvalidUrl(message) => write!(f, "invalid URL: {message}"),
            Self::Transport(message) => write!(f, "fetch transport error: {message}"),
            Self::Unsupported(message) => write!(f, "fetch not implemented: {message}"),
            Self::RedirectLimit(max) => write!(f, "redirect limit ({max} hops) exceeded"),
            Self::RedirectWithoutLocation => f.write_str("redirect response has no Location"),
            Self::InvalidRedirectLocation(message) => {
                write!(f, "invalid redirect location: {message}")
            }
            Self::Cancelled => f.write_str("fetch cancelled by caller"),
        }
    }
}

impl std::error::Error for FetchError {}

/// A configured fetcher. Construction is explicit and performs **no**
/// network I/O (no DNS probes, no auto-updates).
pub struct Fetcher {
    runtime: tokio::runtime::Runtime,
    client: Client<hyper_rustls::HttpsConnector<HttpConnector>, Full<Bytes>>,
    policy: FetchPolicy,
    cache: Option<Arc<dyn CacheStore>>,
    /// Per-phase deadline (request, then body read), ADR-0058.
    timeout: Duration,
}

impl fmt::Debug for Fetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fetcher")
            .field("policy", &self.policy)
            .field("cache", &self.cache.is_some())
            .finish_non_exhaustive()
    }
}

type Https = hyper_rustls::HttpsConnector<HttpConnector>;

impl Fetcher {
    /// Creates a fetcher with `policy` and no cache attached.
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the Tokio runtime or TLS connector
    /// cannot be created (no network request is made here).
    pub fn new(policy: FetchPolicy) -> Result<Self, Error> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(1)
            .thread_name("rustium-fetch")
            .build()
            .map_err(|error| Error::Io(format!("creating fetch runtime: {error}")))?;
        let client = Self::build_client(&runtime)?;
        Ok(Self {
            runtime,
            client,
            policy,
            cache: None,
            timeout: REQUEST_TIMEOUT,
        })
    }

    /// Sets the per-phase fetch timeout (request phase and body
    /// read phase are bounded separately; ADR-0058). Default 10s.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Current per-phase timeout.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        self.timeout
    }

    fn build_client(
        runtime: &tokio::runtime::Runtime,
    ) -> Result<Client<Https, Full<Bytes>>, Error> {
        runtime.block_on(async {
            let https = HttpsConnectorBuilder::new()
                .with_native_roots()
                .map_err(|error| Error::Io(format!("loading native certificates: {error}")))?
                .https_or_http()
                .enable_http1()
                .enable_http2()
                .build();
            Ok(Client::builder(TokioExecutor::new()).build(https))
        })
    }

    /// Attaches a cache store. Without this, every fetch goes to the
    /// network and no response is retained.
    pub fn set_cache(&mut self, cache: Arc<dyn CacheStore>) {
        self.cache = Some(cache);
    }

    /// Resolves and policy-checks a URL before any network operation.
    fn check_url(&self, url: &str) -> Result<(String, Origin), FetchError> {
        // One shared origin parser for every boundary (ADR-0014).
        let origin = Origin::parse(url)
            .map_err(|error: PolicyError| FetchError::InvalidUrl(error.to_string()))?;
        match self.policy.check(&origin) {
            FetchDecision::Allow => Ok((url.to_owned(), origin)),
            FetchDecision::Deny(reason) => Err(FetchError::Denied(reason)),
        }
    }

    /// Policy check for a redirect target (strict origin when third-party
    /// blocking is enabled).
    fn check_redirect_url(&self, url: &str) -> Result<(String, Origin), FetchError> {
        let origin = Origin::parse(url)
            .map_err(|error: PolicyError| FetchError::InvalidUrl(error.to_string()))?;
        match self.policy.allows_redirect(&origin) {
            FetchDecision::Allow => Ok((url.to_owned(), origin)),
            FetchDecision::Deny(reason) => Err(FetchError::Denied(reason)),
        }
    }

    /// Fetches a URL with GET. Redirects are **not** followed by this
    /// entry point; this preserves the v0.1.0 behavior. Callers that
    /// need a bounded redirect chain use [`Self::fetch_with_redirects`].
    ///
    /// # Errors
    /// Returns [`FetchError`] as [`Error::Io`] for policy denials,
    /// invalid URLs and transport failures.
    pub fn fetch(&self, request: &Request) -> Result<Response, Error> {
        self.fetch_once(request, &CancelToken::new())
    }

    /// Fetches a URL with GET, checking `token` before I/O and while
    /// waiting for a response/body (ADR-0035). Cancellation is reported
    /// as a descriptive error; no background task is left behind.
    ///
    /// # Errors
    /// Same as [`Self::fetch`], plus [`FetchError::Cancelled`].
    pub fn fetch_with_cancel(
        &self,
        request: &Request,
        token: &CancelToken,
    ) -> Result<Response, Error> {
        self.fetch_once(request, token)
    }

    /// Fetches a URL with GET, following at most
    /// `redirects.max_hops()` 3xx responses (ADR-0034).
    ///
    /// Every hop gets a fresh `FetchPolicy`/origin check before a socket
    /// is opened. Request headers are sent only on the first hop, so
    /// `Cookie` and `Authorization` never cross an origin boundary.
    /// `Response::url` is the URL of the final response.
    ///
    /// # Errors
    /// Returns an error for policy denials, missing/invalid `Location`,
    /// an exceeded hop limit, invalid URLs and transport failures.
    pub fn fetch_with_redirects(
        &self,
        request: &Request,
        redirects: RedirectPolicy,
    ) -> Result<Response, Error> {
        self.fetch_with_redirects_and_cancel(request, redirects, &CancelToken::new())
    }

    /// Redirect-following variant of [`Self::fetch_with_redirects`] that
    /// also observes a cancellation token on every hop.
    ///
    /// # Errors
    /// Same as [`Self::fetch_with_redirects`], plus cancellation.
    pub fn fetch_with_redirects_and_cancel(
        &self,
        request: &Request,
        redirects: RedirectPolicy,
        token: &CancelToken,
    ) -> Result<Response, Error> {
        if token.is_cancelled() {
            return Err(fetch_to_error(&FetchError::Cancelled));
        }
        if request.method != "GET" && request.method != "POST" {
            return Err(Error::NotImplemented(
                "only GET and POST fetch methods are implemented",
            ));
        }
        let mut url = request.url.clone();
        let mut headers = request.headers.clone();
        // After the first hop, redirects become bodyless GETs with
        // no forwarded headers (the common 301/302/303 behavior;
        // 307/308 method preservation is future work).
        let mut method = request.method.clone();
        let mut body = request.body.clone();
        let mut hops = 0u8;
        loop {
            let hop_request = Request {
                url: url.clone(),
                method: method.clone(),
                headers,
                body: body.clone(),
            };
            if token.is_cancelled() {
                return Err(fetch_to_error(&FetchError::Cancelled));
            }
            let response = self.fetch_once(&hop_request, token)?;
            if !(300..400).contains(&response.status) {
                return Ok(response);
            }
            if hops >= redirects.max_hops() {
                return Err(fetch_to_error(&FetchError::RedirectLimit(
                    redirects.max_hops(),
                )));
            }
            let location = response
                .header("location")
                .ok_or_else(|| fetch_to_error(&FetchError::RedirectWithoutLocation))?;
            let next = resolve_location(&url, location).map_err(|error| fetch_to_error(&error))?;
            // Fail closed before allocating a socket for the next hop.
            self.check_redirect_url(&next)
                .map_err(|error| fetch_to_error(&error))?;
            url = next;
            headers = Vec::new();
            "GET".clone_into(&mut method);
            body = None;
            hops += 1;
        }
    }

    /// One policy-checked request, without following redirects.
    fn fetch_once(&self, request: &Request, token: &CancelToken) -> Result<Response, Error> {
        if token.is_cancelled() {
            return Err(fetch_to_error(&FetchError::Cancelled));
        }
        if request.method != "GET" && request.method != "POST" {
            return Err(Error::NotImplemented(
                "only GET and POST fetch methods are implemented",
            ));
        }
        let (url, _origin) = self
            .check_url(&request.url)
            .map_err(|error| fetch_to_error(&error))?;

        if request.method == "GET"
            && let Some(cache) = &self.cache
            && let Some(cached) = cache.get(&url, SystemTime::now())
            && cached.is_fresh(SystemTime::now())
        {
            return Ok(Response {
                url,
                status: cached.status,
                headers: cached.headers,
                body: cached.body,
                from_cache: true,
            });
        }

        let response = self
            .runtime
            .block_on(async {
                let uri = url
                    .parse::<hyper::Uri>()
                    .map_err(|error| FetchError::InvalidUrl(error.to_string()))?;
                let method = match request.method.as_str() {
                    "POST" => hyper::Method::POST,
                    _ => hyper::Method::GET,
                };
                let mut builder = hyper::Request::builder().uri(uri).method(method);
                for (name, value) in &request.headers {
                    builder = builder.header(name, value);
                }
                let body = Bytes::from(request.body.clone().unwrap_or_default());
                let request = builder
                    .body(Full::<Bytes>::new(body))
                    .map_err(|error| FetchError::InvalidUrl(error.to_string()))?;
                let future = self.client.request(request);
                let response = tokio::select! {
                    biased;
                    () = wait_for_cancellation(token) => return Err(FetchError::Cancelled),
                    result = tokio::time::timeout(self.timeout, future) => {
                        result
                            .map_err(|_| FetchError::Transport("request timed out".to_owned()))?
                            .map_err(|error| FetchError::Transport(error.to_string()))?
                    }
                };
                let status = response.status().as_u16();
                let headers: Vec<(String, String)> = response
                    .headers()
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.as_str().to_owned(),
                            value.to_str().unwrap_or_default().to_owned(),
                        )
                    })
                    .collect();
                let body = tokio::select! {
                    biased;
                    () = wait_for_cancellation(token) => return Err(FetchError::Cancelled),
                    result = tokio::time::timeout(self.timeout, collect_body(response.into_body())) => {
                        result
                            .map_err(|_| FetchError::Transport("body read timed out".to_owned()))?
                            .map_err(|error| FetchError::Transport(error.to_string()))?
                    }
                };
                Ok::<Response, FetchError>(Response {
                    url,
                    status,
                    headers,
                    body,
                    from_cache: false,
                })
            })
            .map_err(|error| fetch_to_error(&error))?;

        // Only successful responses are cacheable; a cached redirect
        // would bypass the per-hop policy checks on a later load.
        if request.method == "GET"
            && let Some(cache) = &self.cache
            && (200..300).contains(&response.status)
            && cache_lifetime(&response.headers).is_some()
        {
            let now = SystemTime::now();
            cache.put(
                &response.url,
                CachedResponse {
                    status: response.status,
                    headers: response.headers.clone(),
                    body: response.body.clone(),
                    stored_at: now,
                },
                now,
            );
        }
        Ok(response)
    }

    /// Convenience wrapper around [`Self::fetch`].
    ///
    /// # Errors
    /// Same as [`Self::fetch`].
    pub fn fetch_url(&self, url: &str) -> Result<Response, Error> {
        self.fetch(&Request::get(url))
    }
}

async fn collect_body(body: Incoming) -> Result<Vec<u8>, hyper::Error> {
    let bytes = body.collect().await?.to_bytes();
    Ok(bytes.to_vec())
}

/// Resolves only when the caller cancels. Polling an `AtomicBool` avoids
/// leaking Tokio-specific types into the public API.
async fn wait_for_cancellation(token: &CancelToken) {
    while !token.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// Resolves a `Location` header against the current URL. Relative
/// locations are supported; the result must be an `http`/`https` URL
/// with a valid origin (ADR-0034).
fn resolve_location(base: &str, location: &str) -> Result<String, FetchError> {
    let base = url::Url::parse(base).map_err(|error| FetchError::InvalidUrl(error.to_string()))?;
    let joined = base
        .join(location)
        .map_err(|error| FetchError::InvalidRedirectLocation(error.to_string()))?;
    Origin::parse(joined.as_str())
        .map_err(|error| FetchError::InvalidRedirectLocation(error.to_string()))?;
    Ok(joined.to_string())
}

fn fetch_to_error(error: &FetchError) -> Error {
    // `Unsupported` is returned before any I/O by `Fetcher::fetch`
    // itself as `Error::NotImplemented`; this mapping is the fallback
    // for all fetch-time failures.
    Error::Io(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn cache_lifetime_parsing() {
        let headers = vec![("Cache-Control".to_owned(), "max-age=60".to_owned())];
        assert_eq!(cache_lifetime(&headers), Some(Duration::from_secs(60)));
        let no_store = vec![("cache-control".to_owned(), "no-store".to_owned())];
        assert_eq!(cache_lifetime(&no_store), None);
        assert_eq!(cache_lifetime(&[]), None);
    }

    #[test]
    fn policy_is_checked_before_any_io() {
        let fetcher = Fetcher::new(FetchPolicy::new(None, true)).expect("fetcher");
        let error = fetcher.fetch_url("http://localhost:1/x").unwrap_err();
        assert!(error.to_string().contains("denied"), "{error}");
    }

    #[test]
    fn invalid_schemes_are_rejected() {
        let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
        let error = fetcher.fetch_url("file:///etc/passwd").unwrap_err();
        assert!(error.to_string().contains("invalid URL"), "{error}");
    }

    #[test]
    fn unsupported_method_fails_loudly() {
        let mut request = Request::get("http://localhost:1/");
        request.method = "PUT".to_owned();
        let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
        let error = fetcher.fetch(&request).unwrap_err();
        assert_eq!(
            error,
            Error::NotImplemented("only GET and POST fetch methods are implemented")
        );
    }

    #[test]
    fn redirect_policy_default_is_bounded() {
        assert_eq!(RedirectPolicy::default().max_hops(), 5);
        assert_eq!(RedirectPolicy::new(0).max_hops(), 0);
    }

    #[test]
    fn cancel_token_is_shared_and_idempotent() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
    }

    #[test]
    fn redirect_locations_resolve_and_are_scheme_checked() {
        let next =
            resolve_location("http://localhost:8080/a/b?x=1", "../c").expect("relative location");
        assert_eq!(next, "http://localhost:8080/c");
        assert!(resolve_location("http://localhost:8080/a", "file:///etc/passwd").is_err());
    }
}
