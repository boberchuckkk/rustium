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
        Self::start_with_headers(body, cache_control, &[])
    }

    fn start_with_headers(
        body: &'static str,
        cache_control: &'static str,
        extra: &[(&'static str, &'static str)],
    ) -> Self {
        Self::start_with_status(body, cache_control, 200, extra)
    }

    fn start_with_status(
        body: &'static str,
        cache_control: &'static str,
        status: u16,
        extra: &[(&'static str, &'static str)],
    ) -> Self {
        Self::start_with_status_and_delay(body, cache_control, status, Duration::ZERO, extra)
    }

    fn start_with_status_and_delay(
        body: &'static str,
        cache_control: &'static str,
        status: u16,
        delay: Duration,
        extra: &[(&'static str, &'static str)],
    ) -> Self {
        let extra: Vec<(String, String)> = extra
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind");
        let port = listener.local_addr().expect("local addr").port();
        let requests = Arc::new(AtomicUsize::new(0));
        let worker_requests = Arc::clone(&requests);
        let worker_extra = extra.clone();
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
                            let extra = worker_extra.clone();
                            let service = service_fn(move |_req: Request<Incoming>| {
                                let body = body;
                                let cache_control = cache_control;
                                let requests = Arc::clone(&requests);
                                let extra = extra.clone();
                                async move {
                                    requests.fetch_add(1, Ordering::Relaxed);
                                    if !delay.is_zero() {
                                        tokio::time::sleep(delay).await;
                                    }
                                    let mut builder = Response::builder()
                                        .status(status)
                                        .header("content-length", body.len())
                                        .header("cache-control", cache_control);
                                    for (name, value) in &extra {
                                        builder = builder.header(name, value);
                                    }
                                    Ok::<_, Infallible>(
                                        builder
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

#[test]
fn response_header_csp_blocks_inline_script_end_to_end() {
    const HTML: &str = "<!DOCTYPE html><html><body><p id=\"t\">before</p>\
                        <script>document.getElementById('t').textContent = 'leaked';</script>\
                        </body></html>";
    let server = Loopback::start_with_headers(
        HTML,
        "no-store",
        &[("content-security-policy", "script-src 'none'")],
    );
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let response = fetcher.fetch_url(&server.url).expect("loopback fetch");
    assert!(response.header("content-security-policy").is_some());

    let security =
        rustium_shell::DocumentSecurity::local_file().with_response_headers(&response.headers);
    let body = String::from_utf8(response.body).expect("utf8 html");
    let page = rustium_shell::render_page_with_scripts_and_security(
        &body,
        rustium_layout::Size {
            width: 200.0,
            height: 100.0,
        },
        &security,
    )
    .expect("scripted render");
    assert_eq!(page.script_errors.len(), 1);
    assert!(page.script_errors[0].contains("blocked by CSP"));
    assert_eq!(server.count(), 1);
}

#[test]
fn redirect_chain_is_followed_and_final_url_is_recorded() {
    let target = Loopback::start("final body", "no-store");
    let location: &'static str = Box::leak(target.url.clone().into_boxed_str());
    let redirect =
        Loopback::start_with_status("redirecting", "no-store", 302, &[("location", location)]);
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let response = fetcher
        .fetch_with_redirects(
            &rustium_network::Request::get(&redirect.url),
            rustium_network::RedirectPolicy::default(),
        )
        .expect("bounded redirect");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"final body");
    assert_eq!(response.url, target.url);
    assert_eq!(redirect.count(), 1);
    assert_eq!(target.count(), 1);
}

#[test]
fn cross_origin_redirect_is_denied_before_the_next_socket() {
    let target = Loopback::start("must not be reached", "no-store");
    let location: &'static str = Box::leak(target.url.clone().into_boxed_str());
    let redirect =
        Loopback::start_with_status("redirecting", "no-store", 302, &[("location", location)]);
    let top = rustium_security::Origin::parse(&redirect.url).expect("origin");
    let fetcher = Fetcher::new(FetchPolicy::new(Some(top), true)).expect("fetcher");
    let error = fetcher
        .fetch_with_redirects(
            &rustium_network::Request::get(&redirect.url),
            rustium_network::RedirectPolicy::default(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("denied"), "{error}");
    assert_eq!(redirect.count(), 1);
    assert_eq!(target.count(), 0, "denied hop must not touch the network");
}

#[test]
fn redirect_without_location_and_loop_are_loud_failures() {
    let missing = Loopback::start_with_status("no location", "no-store", 302, &[]);
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let error = fetcher
        .fetch_with_redirects(
            &rustium_network::Request::get(&missing.url),
            rustium_network::RedirectPolicy::default(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("Location"), "{error}");

    let looping = Loopback::start_with_status("again", "no-store", 302, &[("location", "/loop")]);
    let error = fetcher
        .fetch_with_redirects(
            &rustium_network::Request::get(&looping.url),
            rustium_network::RedirectPolicy::new(2),
        )
        .unwrap_err();
    assert!(error.to_string().contains("redirect limit"), "{error}");
    assert_eq!(looping.count(), 3, "initial request plus two followed hops");
}

#[test]
fn cancelled_before_connect_performs_no_request() {
    let server = Loopback::start("must not be fetched", "no-store");
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let token = rustium_network::CancelToken::new();
    token.cancel();
    let error = fetcher
        .fetch_with_cancel(&rustium_network::Request::get(&server.url), &token)
        .unwrap_err();
    assert!(error.to_string().contains("cancel"), "{error}");
    assert_eq!(
        server.count(),
        0,
        "cancelled fetch must not touch the network"
    );
}

#[test]
fn cancel_during_in_flight_response_stops_the_wait() {
    let server = Loopback::start_with_status_and_delay(
        "slow body",
        "no-store",
        200,
        Duration::from_millis(400),
        &[],
    );
    let fetcher = Fetcher::new(FetchPolicy::new(None, false)).expect("fetcher");
    let token = rustium_network::CancelToken::new();
    let canceller = token.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        canceller.cancel();
    });
    let started = std::time::Instant::now();
    let error = fetcher
        .fetch_with_cancel(&rustium_network::Request::get(&server.url), &token)
        .unwrap_err();
    canceller.join().expect("canceller thread");
    assert!(error.to_string().contains("cancel"), "{error}");
    assert!(
        started.elapsed() < Duration::from_millis(350),
        "cancellation should not wait for the slow response"
    );
    assert_eq!(server.count(), 1);
}

#[test]
fn body_read_times_out() {
    // Raw-socket server: headers + partial body immediately, the
    // rest after 400 ms. The fetcher's 100 ms per-phase timeout
    // must abort the body read (ADR-0058).
    use std::io::{Read, Write};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nhello")
            .expect("write head");
        let _ = stream.flush();
        thread::sleep(Duration::from_millis(400));
        let _ = stream.write_all(b"world");
    });
    let fetcher = Fetcher::new(FetchPolicy::new(None, false))
        .expect("fetcher")
        .with_timeout(Duration::from_millis(100));
    let error = fetcher
        .fetch_url(&format!("http://127.0.0.1:{port}/slow"))
        .unwrap_err();
    assert!(error.to_string().contains("timed out"), "{error}");
    let _ = server.join();
}
