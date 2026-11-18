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

/// A fetch request. Phase 7 supports GET only; other methods fail loudly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Absolute URL (only `http`/`https` are fetchable).
    pub url: String,
    /// HTTP method (currently only `GET` is implemented).
    pub method: String,
    /// Request headers (name/value pairs, in order).
    pub headers: Vec<(String, String)>,
}

impl Request {
    /// Creates a GET request for `url` with no extra headers.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: "GET".to_owned(),
            headers: Vec::new(),
        }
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
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(reason) => write!(f, "fetch denied by policy: {reason:?}"),
            Self::InvalidUrl(message) => write!(f, "invalid URL: {message}"),
            Self::Transport(message) => write!(f, "fetch transport error: {message}"),
            Self::Unsupported(message) => write!(f, "fetch not implemented: {message}"),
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
        })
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
        let parsed =
            url::Url::parse(url).map_err(|error| FetchError::InvalidUrl(error.to_string()))?;
        let host = parsed
            .host_str()
            .ok_or_else(|| FetchError::InvalidUrl("missing host".to_owned()))?;
        let port = parsed
            .port_or_known_default()
            .ok_or_else(|| FetchError::InvalidUrl("missing port".to_owned()))?;
        let origin = Origin::new(parsed.scheme(), host, port)
            .map_err(|error: PolicyError| FetchError::InvalidUrl(error.to_string()))?;
        match self.policy.check(&origin) {
            FetchDecision::Allow => Ok((parsed.to_string(), origin)),
            FetchDecision::Deny(reason) => Err(FetchError::Denied(reason)),
        }
    }

    /// Fetches a URL with GET.
    ///
    /// # Errors
    /// Returns [`FetchError`] as [`Error::Io`] for policy denials,
    /// invalid URLs and transport failures.
    pub fn fetch(&self, request: &Request) -> Result<Response, Error> {
        if request.method != "GET" {
            return Err(Error::NotImplemented("non-GET fetch methods"));
        }
        let (url, _origin) = self
            .check_url(&request.url)
            .map_err(|error| fetch_to_error(&error))?;

        if let Some(cache) = &self.cache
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
                let mut builder = hyper::Request::builder().uri(uri).method("GET");
                for (name, value) in &request.headers {
                    builder = builder.header(name, value);
                }
                let request = builder
                    .body(Full::<Bytes>::new(Bytes::new()))
                    .map_err(|error| FetchError::InvalidUrl(error.to_string()))?;
                let future = self.client.request(request);
                let response = tokio::time::timeout(REQUEST_TIMEOUT, future)
                    .await
                    .map_err(|_| FetchError::Transport("request timed out".to_owned()))?
                    .map_err(|error| FetchError::Transport(error.to_string()))?;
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
                let body = collect_body(response.into_body())
                    .await
                    .map_err(|error| FetchError::Transport(error.to_string()))?;
                Ok::<Response, FetchError>(Response {
                    url,
                    status,
                    headers,
                    body,
                    from_cache: false,
                })
            })
            .map_err(|error| fetch_to_error(&error))?;

        if let Some(cache) = &self.cache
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
    fn non_get_fails_loudly() {
        let mut request = Request::get("http://localhost:1/");
        request.method = "POST".to_owned();
        let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
        let error = fetcher.fetch(&request).unwrap_err();
        assert_eq!(error, Error::NotImplemented("non-GET fetch methods"));
    }
}
