//! `rustium-storage` — HTTP cache and cookie storage (Phase 7,
//! ADR-0013). Both stores are in-memory and explicit: no disk writes,
//! no persistent identifiers, no ambient storage.
//!
//! The cache implements `rustium_network::CacheStore` and is attached
//! to a fetcher by the caller. The cookie jar enforces the privacy
//! rules from SECURITY.md: exact-host scoping, no third-party cookies
//! by default, `Secure` requires TLS, `HttpOnly` is Rust-only.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Mutex;
use std::time::SystemTime;

use rustium_core::Error;
use rustium_network::{CacheStore, CachedResponse, Response, cache_lifetime};
use rustium_security::{Origin, StoragePartition};

/// The version of the `rustium-storage` crate (workspace lockstep).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// An in-memory HTTP cache with FIFO eviction and a byte budget.
///
/// Only responses with `Cache-Control: max-age=N` are stored;
/// `no-store` and responses without a freshness directive are ignored.
/// FIFO (not LRU) is honest and sufficient for the MVP; eviction order
/// is recorded here so no caller assumes LRU semantics.
pub struct HttpCache {
    entries: Mutex<HashMap<String, CachedResponse>>,
    order: Mutex<VecDeque<String>>,
    max_bytes: usize,
    stored_bytes: Mutex<usize>,
}

impl fmt::Debug for HttpCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpCache")
            .field("max_bytes", &self.max_bytes)
            .field("entries", &self.entries.lock().map_or(0, |map| map.len()))
            .finish_non_exhaustive()
    }
}

impl HttpCache {
    /// Creates a cache with a total body-byte budget of `max_bytes`.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            order: Mutex::new(VecDeque::new()),
            max_bytes,
            stored_bytes: Mutex::new(0),
        }
    }

    /// Number of cached entries (for tests/diagnostics).
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the internal lock is poisoned.
    pub fn len(&self) -> Result<usize, Error> {
        self.entries
            .lock()
            .map(|map| map.len())
            .map_err(|_| Error::Io("HTTP cache lock poisoned".to_owned()))
    }

    /// Whether the cache is empty.
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the internal lock is poisoned.
    pub fn is_empty(&self) -> Result<bool, Error> {
        self.len().map(|len| len == 0)
    }

    /// Removes all entries.
    ///
    /// # Errors
    /// Returns [`Error::Io`] if an internal lock is poisoned.
    pub fn clear(&self) -> Result<(), Error> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Io("HTTP cache lock poisoned".to_owned()))?;
        let mut order = self
            .order
            .lock()
            .map_err(|_| Error::Io("HTTP cache lock poisoned".to_owned()))?;
        let mut bytes = self
            .stored_bytes
            .lock()
            .map_err(|_| Error::Io("HTTP cache lock poisoned".to_owned()))?;
        entries.clear();
        order.clear();
        *bytes = 0;
        Ok(())
    }

    fn evict_to_fit(&self, incoming: usize) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        let Ok(mut order) = self.order.lock() else {
            return;
        };
        let Ok(mut bytes) = self.stored_bytes.lock() else {
            return;
        };
        while *bytes + incoming > self.max_bytes {
            let Some(key) = order.pop_front() else {
                break;
            };
            if let Some(removed) = entries.remove(&key) {
                *bytes = bytes.saturating_sub(removed.body.len());
            }
        }
    }
}

impl CacheStore for HttpCache {
    fn get(&self, key: &str, _now: SystemTime) -> Option<CachedResponse> {
        self.entries.lock().ok()?.get(key).cloned()
    }

    fn put(&self, key: &str, response: CachedResponse, _now: SystemTime) {
        if cache_lifetime(&response.headers).is_none() {
            return;
        }
        if let Some(previous) = self.entries.lock().ok().and_then(|mut map| map.remove(key))
            && let Ok(mut bytes) = self.stored_bytes.lock()
        {
            *bytes = bytes.saturating_sub(previous.body.len());
        }
        self.evict_to_fit(response.body.len());
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        if let Ok(mut order) = self.order.lock() {
            order.push_back(key.to_owned());
        }
        if let Ok(mut bytes) = self.stored_bytes.lock() {
            *bytes = bytes.saturating_add(response.body.len());
        }
        entries.insert(key.to_owned(), response);
    }
}

/// An HTTP cache scoped to one document partition (ADR-0036).
///
/// Keys are prefixed with the partition's origin, so a response cached
/// while visiting one document cannot be read by a document from a
/// different origin even when both know the same URL.
pub struct PartitionedHttpCache {
    inner: HttpCache,
    partition: StoragePartition,
}

impl fmt::Debug for PartitionedHttpCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartitionedHttpCache")
            .field("partition", &self.partition)
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl PartitionedHttpCache {
    /// Creates a cache for `partition` with a body-byte budget.
    #[must_use]
    pub fn new(partition: StoragePartition, max_bytes: usize) -> Self {
        Self {
            inner: HttpCache::new(max_bytes),
            partition,
        }
    }

    /// Returns the partition this cache belongs to.
    #[must_use]
    pub const fn partition(&self) -> &StoragePartition {
        &self.partition
    }

    fn scoped_key(&self, key: &str) -> String {
        format!("{}\0{key}", self.partition)
    }
}

impl CacheStore for PartitionedHttpCache {
    fn get(&self, key: &str, now: SystemTime) -> Option<CachedResponse> {
        self.inner.get(&self.scoped_key(key), now)
    }

    fn put(&self, key: &str, response: CachedResponse, now: SystemTime) {
        self.inner.put(&self.scoped_key(key), response, now);
    }
}

/// One stored cookie. The model is the subset needed for Phase 7's
/// privacy guarantees; `SameSite` is conservative (exact host only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    /// Cookie name.
    pub name: String,
    /// Cookie value.
    pub value: String,
    /// Host the cookie is scoped to (exact match; no subdomains).
    pub domain: String,
    /// Cookie path prefix.
    pub path: String,
    /// Whether the cookie may only be sent over TLS.
    pub secure: bool,
    /// Whether script access is forbidden.
    pub http_only: bool,
    /// Optional expiry; absent means a session cookie.
    pub expires: Option<SystemTime>,
}

impl Cookie {
    /// Parses one `Set-Cookie` header value from `response`.
    ///
    /// Returns `None` when the cookie is malformed or tries to set a
    /// domain that does not equal the response host (fail closed).
    #[must_use]
    pub fn parse(set_cookie: &str, response_url: &str, now: SystemTime) -> Option<Self> {
        let parsed = url::Url::parse(response_url).ok()?;
        let host = parsed.host_str()?.to_ascii_lowercase();
        let mut name = None;
        let mut value = None;
        let mut domain = host.clone();
        let mut path = "/".to_owned();
        let mut secure = false;
        let mut http_only = false;
        let mut expires = None;
        for part in set_cookie.split(';') {
            let part = part.trim();
            let (key, val) = part.split_once('=').unwrap_or((part, ""));
            if name.is_none() {
                name = Some(key.trim().to_owned());
                value = Some(val.trim().to_owned());
                continue;
            }
            match key.trim().to_ascii_lowercase().as_str() {
                "domain" => domain = val.trim().trim_start_matches('.').to_ascii_lowercase(),
                "path" => val.trim().clone_into(&mut path),
                "secure" => secure = true,
                "httponly" => http_only = true,
                "expires" | "max-age" => {
                    // Expiry parsing is deliberately limited: an
                    // unparseable lifetime means a session cookie, never
                    // an infinite one.
                    expires = parse_max_age(val).map(|seconds| now + seconds);
                }
                _ => {}
            }
        }
        if domain != host {
            return None;
        }
        Some(Self {
            name: name.filter(|name| !name.is_empty())?,
            value: value.filter(|value| !value.is_empty())?,
            domain,
            path,
            secure,
            http_only,
            expires,
        })
    }

    /// Whether this cookie is expired at `now`.
    #[must_use]
    pub fn is_expired(&self, now: SystemTime) -> bool {
        self.expires.is_some_and(|expires| now >= expires)
    }
}

fn parse_max_age(value: &str) -> Option<std::time::Duration> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(std::time::Duration::from_secs)
}

/// In-memory cookie jar with privacy-preserving send policy.
pub struct CookieJar {
    cookies: Mutex<Vec<Cookie>>,
    top_level: Option<Origin>,
    /// When true, `top_level` is a strict storage partition rather than
    /// the looser same-site privacy anchor (ADR-0036).
    strict_partition: bool,
}

impl fmt::Debug for CookieJar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieJar")
            .field("top_level", &self.top_level)
            .finish_non_exhaustive()
    }
}

impl CookieJar {
    /// Creates a jar. With `top_level`, cookies are only sent to the
    /// same site (scheme + exact host); with `None`, the same exact-host
    /// rule applies but there is no site anchor to compare against.
    #[must_use]
    pub const fn new(top_level: Option<Origin>) -> Self {
        Self {
            cookies: Mutex::new(Vec::new()),
            top_level,
            strict_partition: false,
        }
    }

    /// Creates a jar isolated to one storage partition. Cookies are
    /// then sent only to the partition's exact origin, including the
    /// port, so two documents from different origins cannot share them.
    #[must_use]
    pub fn for_partition(partition: &StoragePartition) -> Self {
        Self {
            cookies: Mutex::new(Vec::new()),
            top_level: Some(partition.origin().clone()),
            strict_partition: true,
        }
    }

    /// Stores cookies from an explicit response. `now` is supplied by
    /// the caller so expiry is deterministic in tests.
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the lock is poisoned.
    pub fn store_response(&self, response: &Response, now: SystemTime) -> Result<usize, Error> {
        let mut cookies = self
            .cookies
            .lock()
            .map_err(|_| Error::Io("cookie jar lock poisoned".to_owned()))?;
        cookies.retain(|cookie| !cookie.is_expired(now));
        let mut stored = 0;
        for (name, value) in &response.headers {
            if !name.eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            if let Some(cookie) = Cookie::parse(value, &response.url, now) {
                cookies.retain(|old| !(old.name == cookie.name && old.domain == cookie.domain));
                cookies.push(cookie);
                stored += 1;
            }
        }
        Ok(stored)
    }

    /// Returns the `Cookie` header value for `origin`, applying all
    /// privacy filters. `for_script` hides `HttpOnly` cookies.
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the lock is poisoned.
    pub fn cookies_for(
        &self,
        origin: &Origin,
        for_script: bool,
    ) -> Result<Vec<(String, String)>, Error> {
        if let Some(top) = &self.top_level {
            let allowed = if self.strict_partition {
                top.same_origin(origin)
            } else {
                top.same_site(origin)
            };
            if !allowed {
                return Ok(Vec::new());
            }
        }
        let cookies = self
            .cookies
            .lock()
            .map_err(|_| Error::Io("cookie jar lock poisoned".to_owned()))?;
        let now = SystemTime::now();
        let mut result = Vec::new();
        for cookie in cookies.iter() {
            if cookie.domain != origin.host() || cookie.is_expired(now) {
                continue;
            }
            if cookie.secure && origin.scheme() != "https" {
                continue;
            }
            if for_script && cookie.http_only {
                continue;
            }
            result.push((cookie.name.clone(), cookie.value.clone()));
        }
        Ok(result)
    }

    /// Number of stored cookies (for tests/diagnostics).
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the lock is poisoned.
    pub fn len(&self) -> Result<usize, Error> {
        self.cookies
            .lock()
            .map(|cookies| cookies.len())
            .map_err(|_| Error::Io("cookie jar lock poisoned".to_owned()))
    }
    /// Snapshot of all currently stored cookies (persistence,
    /// ADR-0058).
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the lock is poisoned.
    pub fn snapshot(&self) -> Result<Vec<Cookie>, Error> {
        let cookies = self
            .cookies
            .lock()
            .map_err(|_| Error::Io("cookie jar lock poisoned".to_owned()))?;
        Ok(cookies.clone())
    }

    /// Whether no cookies are stored (for tests/diagnostics).
    ///
    /// # Errors
    /// Returns [`Error::Io`] if the lock is poisoned.
    pub fn is_empty(&self) -> Result<bool, Error> {
        self.len().map(|len| len == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(url: &str, headers: &[(&str, &str)]) -> Response {
        Response {
            url: url.to_owned(),
            status: 200,
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: Vec::new(),
            from_cache: false,
        }
    }

    fn origin(scheme: &str, host: &str) -> Origin {
        Origin::new(scheme, host, if scheme == "https" { 443 } else { 80 }).expect("origin")
    }

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn cache_stores_only_fresh_responses() {
        let cache = HttpCache::new(1024);
        let now = SystemTime::now();
        cache.put(
            "http://a/",
            CachedResponse {
                status: 200,
                headers: vec![("cache-control".into(), "max-age=60".into())],
                body: vec![1, 2, 3],
                stored_at: now,
            },
            now,
        );
        assert_eq!(cache.len().unwrap(), 1);
        assert!(cache.get("http://a/", now).unwrap().is_fresh(now));

        cache.put(
            "http://b/",
            CachedResponse {
                status: 200,
                headers: vec![("cache-control".into(), "no-store".into())],
                body: vec![4],
                stored_at: now,
            },
            now,
        );
        assert_eq!(cache.len().unwrap(), 1);
    }

    #[test]
    fn cache_evicts_within_byte_budget() {
        let cache = HttpCache::new(4);
        let now = SystemTime::now();
        for (key, size) in [("a", 3usize), ("b", 3)] {
            cache.put(
                key,
                CachedResponse {
                    status: 200,
                    headers: vec![("cache-control".into(), "max-age=60".into())],
                    body: vec![0; size],
                    stored_at: now,
                },
                now,
            );
        }
        assert_eq!(cache.len().unwrap(), 1);
    }

    #[test]
    fn cookies_are_host_scoped() {
        let jar = CookieJar::new(None);
        let now = SystemTime::now();
        jar.store_response(
            &response("http://a.example/", &[("Set-Cookie", "sid=secret; Path=/")]),
            now,
        )
        .unwrap();
        assert_eq!(
            jar.cookies_for(&origin("http", "a.example"), false)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            jar.cookies_for(&origin("http", "b.example"), false)
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn secure_and_httponly_cookies_are_filtered() {
        let jar = CookieJar::new(None);
        let now = SystemTime::now();
        jar.store_response(
            &response(
                "https://a.example/",
                &[("Set-Cookie", "s=1; Secure; HttpOnly")],
            ),
            now,
        )
        .unwrap();
        assert_eq!(
            jar.cookies_for(&origin("http", "a.example"), false)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            jar.cookies_for(&origin("https", "a.example"), true)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            jar.cookies_for(&origin("https", "a.example"), false)
                .unwrap(),
            vec![("s".to_owned(), "1".to_owned())]
        );
    }

    #[test]
    fn third_party_cookies_are_blocked() {
        let jar = CookieJar::new(Some(origin("https", "first.example")));
        jar.store_response(
            &response("https://third.example/", &[("Set-Cookie", "t=1")]),
            SystemTime::now(),
        )
        .unwrap();
        // Storage from an explicit response is retained, but the send
        // policy never exposes it to the third party (or to the first
        // party: that cookie belongs to third.example only).
        assert_eq!(jar.len().unwrap(), 1);
        assert_eq!(
            jar.cookies_for(&origin("https", "third.example"), false)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            jar.cookies_for(&origin("https", "first.example"), false)
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn cross_domain_cookie_setting_is_rejected() {
        let now = SystemTime::now();
        assert!(Cookie::parse("sid=x; Domain=evil.example", "http://good.example/", now).is_none());
    }

    #[test]
    fn partitioned_caches_do_not_share_entries() {
        let now = SystemTime::now();
        let first =
            PartitionedHttpCache::new(StoragePartition::new(origin("http", "a.example")), 1024);
        let second =
            PartitionedHttpCache::new(StoragePartition::new(origin("http", "b.example")), 1024);
        let cached = CachedResponse {
            status: 200,
            headers: vec![("cache-control".to_owned(), "max-age=60".to_owned())],
            body: b"secret".to_vec(),
            stored_at: now,
        };
        first.put("http://shared.example/resource", cached, now);
        assert!(first.get("http://shared.example/resource", now).is_some());
        assert!(second.get("http://shared.example/resource", now).is_none());
    }

    #[test]
    fn partitioned_cookie_jars_are_origin_scoped() {
        let partition = StoragePartition::new(origin("http", "a.example"));
        let jar = CookieJar::for_partition(&partition);
        jar.store_response(
            &response("http://a.example/", &[("Set-Cookie", "sid=secret")]),
            SystemTime::now(),
        )
        .unwrap();
        assert_eq!(
            jar.cookies_for(&origin("http", "a.example"), false)
                .unwrap()
                .len(),
            1
        );
        // Same host, different port: a different origin and a different
        // document partition, so no cookie is sent.
        let other_port = Origin::new("http", "a.example", 8080).expect("origin");
        assert_eq!(jar.cookies_for(&other_port, false).unwrap().len(), 0);
    }
}
