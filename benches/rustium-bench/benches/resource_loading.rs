//! Resource-loading benchmarks (Phase 7, ADR-0013): a deterministic
//! loopback HTTP/1.1 server — no external network access. Measures
//! the full fetch pipeline and cache-hit path.

#![allow(missing_docs)]

use std::hint::black_box;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use criterion::{Criterion, criterion_group, criterion_main};
use rustium_network::Fetcher;
use rustium_security::FetchPolicy;
use rustium_storage::HttpCache;

/// Four accept threads keep up with criterion's request rate; each
/// response closes its connection so hyper cannot reuse a stale socket.
struct Loopback {
    url: String,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl Loopback {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind");
        let addr = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let mut workers = Vec::new();
        for _ in 0..4 {
            let listener = listener.try_clone().expect("clone listener");
            let stop = Arc::clone(&stop);
            workers.push(thread::spawn(move || {
                while let Ok((mut stream, _)) = listener.accept() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut buffer = [0u8; 2048];
                    let _ = stream.read(&mut buffer);
                    let body = b"resource payload for loading benchmarks";
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nCache-Control: max-age=60\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        String::from_utf8_lossy(body)
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
            }));
        }
        Self {
            url: format!("http://127.0.0.1:{}/resource", addr.port()),
            addr,
            stop,
            workers,
        }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake every blocking accept with one connection per worker.
        for _ in 0..self.workers.len() {
            let _ = TcpStream::connect(self.addr);
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn bench_fetch(c: &mut Criterion) {
    let server = Loopback::start();
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    c.bench_function("resource_loading/fetch_loopback", |b| {
        b.iter(|| {
            let response = fetcher.fetch_url(black_box(&server.url)).expect("fetch");
            black_box(response.body.len());
        });
    });
}

fn bench_cache_hit(c: &mut Criterion) {
    let server = Loopback::start();
    let mut fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    fetcher.set_cache(Arc::new(HttpCache::new(64 * 1024)));
    fetcher.fetch_url(&server.url).expect("prime cache");
    c.bench_function("resource_loading/cache_hit", |b| {
        b.iter(|| {
            let response = fetcher
                .fetch_url(black_box(&server.url))
                .expect("cache hit");
            black_box(response.from_cache);
        });
    });
}

criterion_group!(benches, bench_fetch, bench_cache_hit);
criterion_main!(benches);
