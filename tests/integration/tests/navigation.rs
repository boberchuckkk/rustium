//! P7-0 navigation gate (ADR-0053): `PageSession::load_url` follows
//! redirects, records the final URL, executes inline scripts and
//! honors response-header CSP over loopback HTTP only.

use std::convert::Infallible;
use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rustium_layout::{DisplayItem, Size};
use rustium_shell::PageSession;

const VIEWPORT: Size = Size {
    width: 320.0,
    height: 200.0,
};

const SCRIPTED_BODY: &str = "<!DOCTYPE html><html><body><p id=\"s\">initial</p>\
    <script>document.getElementById('s').textContent = 'loaded';</script></body></html>";

/// Loopback server with path routing:
/// `/old` 302→`/new`, `/new` scripted body, `/csp` scripted body with
/// `script-src 'none'`, anything else 404 with a body.
struct Router {
    base: String,
    // Never joined: the server lives for the test process duration.
    #[allow(dead_code)]
    worker: Option<JoinHandle<()>>,
}

impl Router {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind");
        let port = listener.local_addr().expect("local addr").port();
        let worker = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio server runtime");
            listener.set_nonblocking(true).expect("nonblocking");
            runtime.block_on(async move {
                let listener =
                    tokio::net::TcpListener::from_std(listener).expect("async listener");
                loop {
                    match listener.accept().await {
                        Ok((stream, _)) => {
                            let service = service_fn(|req: Request<Incoming>| async move {
                                let (status, headers, body): (StatusCode, Vec<(&str, &str)>, &str) =
                                    match req.uri().path() {
                                        "/old" => (
                                            StatusCode::FOUND,
                                            vec![("location", "/new")],
                                            "",
                                        ),
                                        "/csp" => (
                                            StatusCode::OK,
                                            vec![(
                                                "content-security-policy",
                                                "script-src 'none'",
                                            )],
                                            SCRIPTED_BODY,
                                        ),
                                        "/new" => (StatusCode::OK, vec![], SCRIPTED_BODY),
                                        _ => (
                                            StatusCode::NOT_FOUND,
                                            vec![],
                                            "<!DOCTYPE html><html><body><p>not here</p></body></html>",
                                        ),
                                    };
                                let mut builder = Response::builder()
                                    .status(status)
                                    .header("content-length", body.len());
                                for (name, value) in headers {
                                    builder = builder.header(name, value);
                                }
                                Ok::<_, Infallible>(
                                    builder
                                        .body(Full::new(Bytes::from_static(body.as_bytes())))
                                        .expect("valid response"),
                                )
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
            base: format!("http://127.0.0.1:{port}"),
            worker: Some(worker),
        }
    }
}

fn page_texts(session: &PageSession) -> Vec<String> {
    session
        .display_list()
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn navigation_follows_redirects_records_final_url_and_runs_scripts() {
    let server = Router::start();
    let session = PageSession::load_url(&format!("{}/old", server.base), VIEWPORT).expect("load");
    assert_eq!(session.url(), Some(format!("{}/new", server.base).as_str()));
    assert!(
        session.script_errors().is_empty(),
        "{:?}",
        session.script_errors()
    );
    assert!(
        page_texts(&session).iter().any(|t| t == "loaded"),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn navigation_response_csp_blocks_inline_script() {
    let server = Router::start();
    let session = PageSession::load_url(&format!("{}/csp", server.base), VIEWPORT).expect("load");
    assert_eq!(session.url(), Some(format!("{}/csp", server.base).as_str()));
    let texts = page_texts(&session);
    assert!(texts.iter().any(|t| t == "initial"), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "loaded"), "{texts:?}");
    assert!(
        session
            .script_errors()
            .iter()
            .any(|e| e.contains("blocked by CSP")),
        "{:?}",
        session.script_errors()
    );
}

#[test]
fn navigation_404_body_still_renders() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/missing", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.url(),
        Some(format!("{}/missing", server.base).as_str())
    );
    assert!(
        page_texts(&session).iter().any(|t| t.contains("not here")),
        "{:?}",
        page_texts(&session)
    );
}
