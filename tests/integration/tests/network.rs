//! Phase 7 integration gate: real HTTP over loopback only (ADR-0013).
//! No automated test contacts an external host.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rustium_network::Fetcher;
use rustium_security::FetchPolicy;
use rustium_storage::HttpCache;

/// Minimal deterministic HTTP/1.1 server bound to an ephemeral
/// loopback port. Counts accepted connections so privacy tests can
/// assert that *no request happened*.
struct Loopback {
    url: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Loopback {
    fn start(body: &'static str, cache_control: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind");
        let port = listener.local_addr().expect("local addr").port();
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_requests = Arc::clone(&requests);
        let worker = thread::spawn(move || {
            listener.set_nonblocking(true).expect("nonblocking");
            while !worker_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        worker_requests.fetch_add(1, Ordering::Relaxed);
                        // Read the complete request header before
                        // responding: a premature close makes hyper's
                        // client report SendRequest errors under load.
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut request = Vec::new();
                        let mut buffer = [0u8; 1024];
                        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                            match stream.read(&mut buffer) {
                                Ok(0) | Err(_) => break,
                                Ok(count) => request.extend_from_slice(&buffer[..count]),
                            }
                        }
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            cache_control,
                            body
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                        let _ = stream.shutdown(std::net::Shutdown::Write);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://127.0.0.1:{port}/resource"),
            requests,
            stop,
            worker: Some(worker),
        }
    }

    fn count(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[test]
fn fetch_reads_from_loopback_only() {
    let server = Loopback::start("loopback body", "Cache-Control: no-store");
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let response = fetcher.fetch_url(&server.url).expect("loopback fetch");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"loopback body");
    assert!(!response.from_cache);
    assert_eq!(server.count(), 1);
}

#[test]
fn denied_policy_performs_no_network_io() {
    let server = Loopback::start("must not be fetched", "Cache-Control: no-store");
    let fetcher = Fetcher::new(FetchPolicy::new(None, true)).expect("fetcher");
    let error = fetcher.fetch_url(&server.url).unwrap_err();
    assert!(error.to_string().contains("denied"), "{error}");
    assert_eq!(server.count(), 0, "denied fetch must not touch the network");
}

#[test]
fn cache_serves_second_fetch_without_request() {
    let server = Loopback::start("cached body", "Cache-Control: max-age=60");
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
    let server = Loopback::start("nothing", "Cache-Control: no-store");
    let mut fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    fetcher.set_cache(Arc::new(HttpCache::new(4096)));
    thread::sleep(Duration::from_millis(50));
    drop(fetcher);
    assert_eq!(server.count(), 0, "no background or speculative requests");
}
