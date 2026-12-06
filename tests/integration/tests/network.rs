//! Phase 7 integration gate: real HTTP over loopback only (ADR-0013).
//! The test server is hyper's own HTTP/1.1 implementation on a local
//! ephemeral port — no external host is contacted.

use std::convert::Infallible;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use rustium_network::Fetcher;
use rustium_security::FetchPolicy;
use rustium_storage::HttpCache;

/// Minimal HTTP/1.1 server bound to an ephemeral loopback port.
/// Counts handled requests so privacy tests can assert that *no
/// request happened*.
struct Loopback {
    url: String,
    requests: Arc<AtomicUsize>,
    worker: Option<JoinHandle<()>>,
}

impl Loopback {
    fn start(body: &'static str, cache_control: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind");
        let port = listener.local_addr().expect("local addr").port();
        let requests = Arc::new(AtomicUsize::new(0));
        let worker_requests = Arc::clone(&requests);
        let worker = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio server runtime");
            listener.set_nonblocking(true).expect("nonblocking");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).expect("async listener");
                loop {
                    match listener.accept().await {
                        Ok((stream, _)) => {
                            let requests = Arc::clone(&worker_requests);
                            let service = service_fn(move |_req: Request<Incoming>| {
                                let body = body;
                                let cache_control = cache_control;
                                let requests = Arc::clone(&requests);
                                async move {
                                    requests.fetch_add(1, Ordering::Relaxed);
                                    Ok::<_, Infallible>(
                                        Response::builder()
                                            .status(200)
                                            .header("content-length", body.len())
                                            .header("cache-control", cache_control)
                                            .body(Full::new(Bytes::from_static(body.as_bytes())))
                                            .expect("valid response"),
                                    )
                                }
                            });
                            tokio::spawn(async move {
                                let _ = http1::Builder::new()
                                    .serve_connection(TokioIo::new(stream), service)
                                    .await;
                            });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            tokio::time::sleep(Duration::from_millis(1)).await;
                        }
                        Err(_) => break,
                    }
                }
            });
        });
        Self {
            url: format!("http://127.0.0.1:{port}/resource"),
            requests,
            worker: Some(worker),
        }
    }

    fn count(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            // The worker loop runs forever; aborting its thread on
            // process exit is fine for a diagnostic server. Detach it
            // so tests never hang on a blocking accept.
            let _ = worker;
        }
    }
}

#[test]
fn fetch_reads_from_loopback_only() {
    let server = Loopback::start("loopback body", "no-store");
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let response = fetcher.fetch_url(&server.url).expect("loopback fetch");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"loopback body");
    assert!(!response.from_cache);
    assert_eq!(server.count(), 1);
}

#[test]
fn denied_policy_performs_no_network_io() {
    let server = Loopback::start("must not be fetched", "no-store");
    let fetcher = Fetcher::new(FetchPolicy::new(None, true)).expect("fetcher");
    let error = fetcher.fetch_url(&server.url).unwrap_err();
    assert!(error.to_string().contains("denied"), "{error}");
    assert_eq!(server.count(), 0, "denied fetch must not touch the network");
}

#[test]
fn cache_serves_second_fetch_without_request() {
    let server = Loopback::start("cached body", "max-age=60");
    let mut fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    fetcher.set_cache(Arc::new(HttpCache::new(4096)));
    let first = fetcher.fetch_url(&server.url).expect("first fetch");
    let second = fetcher.fetch_url(&server.url).expect("second fetch");
    assert!(!first.from_cache);
    assert!(second.from_cache);
    assert_eq!(second.body, b"cached body");
    assert_eq!(server.count(), 1, "cache hit must not hit the network");
}

#[test]
fn idle_fetcher_makes_no_requests() {
    let server = Loopback::start("nothing", "no-store");
    let mut fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    fetcher.set_cache(Arc::new(HttpCache::new(4096)));
    thread::sleep(Duration::from_millis(50));
    drop(fetcher);
    assert_eq!(server.count(), 0, "no background or speculative requests");
}
