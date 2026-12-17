//! P7-0 navigation gate (ADR-0053): `PageSession::load_url` follows
//! redirects, records the final URL, executes inline scripts and
//! honors response-header CSP over loopback HTTP only.

use std::convert::Infallible;
use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use http_body_util::{BodyExt as _, Full};
use hyper::body::{Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rustium_layout::{Color, DisplayItem, Size};
use rustium_shell::PageSession;
use rustium_storage::CookieJar;
use std::sync::Arc;

const VIEWPORT: Size = Size {
    width: 320.0,
    height: 200.0,
};

const SCRIPTED_BODY: &str = "<!DOCTYPE html><html><body><p id=\"s\">initial</p>\
    <script>document.getElementById('s').textContent = 'loaded';</script></body></html>";

const STYLED_BODY: &str = "<!DOCTYPE html><html><head>\
    <link rel=\"stylesheet\" href=\"style.css\"></head>\
    <body><p>styled text</p></body></html>";

const EXTERNAL_SCRIPT_BODY: &str = "<!DOCTYPE html><html><head>\
    <script src=\"app.js\"></script></head>\
    <body><p id=\"s\">initial</p></body></html>";

/// A 1x1 red PNG generated through the engine's own encoder.
fn red_dot_png() -> Vec<u8> {
    let mut raster = rustium_renderer::Raster::new(1, 1);
    raster.fill_rect(
        rustium_layout::Rect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        },
        Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        },
    );
    raster.encode_png().expect("png encode")
}

/// A minimal 1x1 gray baseline JPEG (ADR-0066 test fixture).
fn tiny_jpeg() -> Vec<u8> {
    vec![
        255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 1, 0, 96, 0, 96, 0, 0, 255, 219, 0, 67,
        0, 8, 6, 6, 7, 6, 5, 8, 7, 7, 7, 9, 9, 8, 10, 12, 20, 13, 12, 11, 11, 12, 25, 18, 19, 15,
        20, 29, 26, 31, 30, 29, 26, 28, 28, 32, 36, 46, 39, 32, 34, 44, 35, 28, 28, 40, 55, 41, 44,
        48, 49, 52, 52, 52, 31, 39, 57, 61, 56, 50, 60, 46, 51, 52, 50, 255, 192, 0, 11, 8, 0, 1,
        0, 1, 1, 1, 17, 0, 255, 196, 0, 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        9, 255, 196, 0, 20, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 218, 0, 8,
        1, 1, 0, 0, 63, 0, 42, 159, 255, 217,
    ]
}

/// HTML body whose text is "Привет" encoded in windows-1251
/// (bytes CF F0 E8 E2 E5 F2), for charset decoding tests (ADR-0060).
fn cp1251_body(prefix: &str) -> Bytes {
    let mut body = prefix.as_bytes().to_vec();
    body.extend_from_slice(&[0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]);
    body.extend_from_slice(b"</p></body></html>");
    Bytes::from(body)
}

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
    // Route table and accept loop in one function: test scaffolding.
    #[allow(clippy::too_many_lines)]
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind");
        let port = listener.local_addr().expect("local addr").port();
        let png = red_dot_png();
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
                            let png = png.clone();
                            let service = service_fn(move |req: Request<Incoming>| {
                                let png = png.clone();
                                async move {
                                    let path = req.uri().path().to_owned();
                                    let query = req.uri().query().unwrap_or_default().to_owned();
                                    let cookie = req
                                        .headers()
                                        .get("cookie")
                                        .and_then(|value| value.to_str().ok())
                                        .unwrap_or_default()
                                        .to_owned();
                                    let posted = if path == "/login" {
                                        match req.into_body().collect().await {
                                            Ok(collected) => {
                                                String::from_utf8_lossy(&collected.to_bytes())
                                                    .into_owned()
                                            }
                                            Err(_) => String::new(),
                                        }
                                    } else {
                                        String::new()
                                    };
                                    let (status, headers, body): (
                                        StatusCode,
                                        Vec<(String, String)>,
                                        Bytes,
                                    ) = match path.as_str() {
                                        "/old" => (
                                            StatusCode::FOUND,
                                            vec![("location".into(), "/new".into())],
                                            Bytes::new(),
                                        ),
                                        "/csp" => (
                                            StatusCode::OK,
                                            vec![(
                                                "content-security-policy".into(),
                                                "script-src 'none'".into(),
                                            )],
                                            Bytes::from_static(SCRIPTED_BODY.as_bytes()),
                                        ),
                                        "/cp1251-header" => (
                                            StatusCode::OK,
                                            vec![(
                                                "content-type".into(),
                                                "text/html; charset=windows-1251".into(),
                                            )],
                                            cp1251_body(
                                                "<!DOCTYPE html><html><body><p>",
                                            ),
                                        ),
                                        "/cp1251-meta" => (
                                            StatusCode::OK,
                                            vec![],
                                            cp1251_body(
                                                "<!DOCTYPE html><html><head><meta charset=\"windows-1251\"></head><body><p>",
                                            ),
                                        ),
                                        "/new" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(SCRIPTED_BODY.as_bytes()),
                                        ),
                                        "/styled" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(STYLED_BODY.as_bytes()),
                                        ),
                                        "/style.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"p { background-color: #ff0000; }".as_ref(),
                                            ),
                                        ),
                                        "/importpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><link rel=\"stylesheet\" href=\"/assets/main.css\"></head><body><p>imported</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/mediapage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><style>@media (min-width: 100px) { p { background-color: #00ff00; } } @media (max-width: 100px) { p { background-color: #ff0000; } }</style></head><body><p>mq</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/storage1" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p id=\"s\">one</p><script>localStorage.setItem('token', 'kept'); sessionStorage.setItem('temp', 'x'); location.href = 'storage2';</script></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/storage2" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p id=\"s\">two</p><script>document.getElementById('s').textContent = 'local=' + localStorage.getItem('token') + ' session=' + sessionStorage.getItem('temp') + ' history=' + history.length;</script></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/modulepage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p id=\"s\">initial</p><script type=\"module\" src=\"/mods/main.mjs\"></script></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/mods/main.mjs" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"import { label } from './helper.mjs'; document.getElementById('s').textContent = label;"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/mods/helper.mjs" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"export const label = 'module executed';".as_ref(),
                                            ),
                                        ),
                                        "/pushpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p id=\"s\">x</p><script>history.pushState({n:1}, '', '/pushed'); document.getElementById('s').textContent = 'pushed ' + location.href;</script></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/assets/main.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"@import \"theme.css\";".as_ref(),
                                            ),
                                        ),
                                        "/assets/theme.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"@import \"deep.css\";".as_ref(),
                                            ),
                                        ),
                                        "/assets/deep.css" | "/order/theme.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"p { background-color: #00ff00; }".as_ref(),
                                            ),
                                        ),
                                        "/importorder" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><link rel=\"stylesheet\" href=\"/order/main.css\"></head><body><p>ordered</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/order/main.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"@import \"theme.css\"; p { background-color: #ff0000; }"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/cyclepage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><link rel=\"stylesheet\" href=\"/cycle.css\"></head><body><p>cyclic</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/cycle.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"@import \"cycle.css\"; p { background-color: #0000ff; }"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/scripted-ext" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                EXTERNAL_SCRIPT_BODY.as_bytes(),
                                            ),
                                        ),
                                        "/csp-ext" => (
                                            StatusCode::OK,
                                            vec![(
                                                "content-security-policy".into(),
                                                "script-src 'none'".into(),
                                            )],
                                            Bytes::from_static(
                                                EXTERNAL_SCRIPT_BODY.as_bytes(),
                                            ),
                                        ),
                                        "/app.js" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"document.getElementById('s').textContent = 'external loaded';"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/medialinkpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><link rel=\"stylesheet\" href=\"/print.css\" media=\"print\"><style media=\"print\">p { color: #123456; }</style></head><body><p>mq</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/print.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"p { background-color: #0000ff; }".as_ref(),
                                            ),
                                        ),
                                        "/importmediapage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><link rel=\"stylesheet\" href=\"/cond/main.css\"></head><body><p>mq</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/cond/main.css" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"@import \"theme.css\" print; @import \"theme2.css\" screen;"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/cond/theme.css" | "/cond/theme2.css" => {
                                            let css = if path == "/cond/theme.css" {
                                                b"p { background-color: #0000ff; }".as_ref()
                                            } else {
                                                b"p { background-color: #00ff00; }".as_ref()
                                            };
                                            (StatusCode::OK, vec![], Bytes::from_static(css))
                                        }
                                        "/basepage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><base href=\"/other/\"><script src=\"app.js\"></script></head><body><p id=\"s\">initial</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/other/app.js" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"document.getElementById('s').textContent = 'base loaded';"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/baseanchor" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><head><base href=\"/other/\"></head><body><a href=\"target\">go</a></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/other/target" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p>arrived via base</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/imgpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><img src=\"dot.png\"></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/dot.png" => {
                                            (StatusCode::OK, vec![], Bytes::from(png.clone()))
                                        }
                                        "/jpegpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><img src=\"photo.jpg\"></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/photo.jpg" => {
                                            (StatusCode::OK, vec![], Bytes::from(tiny_jpeg()))
                                        }
                                        "/set" => (
                                            StatusCode::OK,
                                            vec![(
                                                "set-cookie".into(),
                                                "sid=abc123; Path=/".into(),
                                            )],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p>set</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/whoami" => {
                                            let body = if cookie.contains("sid=abc123") {
                                                "<!DOCTYPE html><html><body><p>cookie: yes</p></body></html>"
                                            } else {
                                                "<!DOCTYPE html><html><body><p>cookie: no</p></body></html>"
                                            };
                                            (
                                                StatusCode::OK,
                                                vec![],
                                                Bytes::from_static(body.as_bytes()),
                                            )
                                        }
                                        "/formpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body>\
                                                <form action=\"/search\" method=\"get\">\
                                                <input id=\"q\" name=\"q\" value=\"rust lang&amp;co\" \
                                                style=\"width: 200px; height: 20px; background-color: #ff0000;\">\
                                                <button type=\"submit\" style=\"width: 60px; height: 20px; background-color: #00ff00;\">Go</button>\
                                                </form></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/search" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from(format!(
                                                "<!DOCTYPE html><html><body><p>query: {query}</p></body></html>"
                                            )),
                                        ),
                                        "/loginpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body>\
                                                <form action=\"/login\" method=\"post\">\
                                                <input name=\"user\" value=\"a\">\
                                                <input name=\"pass\" value=\"b\">\
                                                <button type=\"submit\" style=\"width: 60px; height: 20px; background-color: #00ff00;\">Log in</button>\
                                                </form></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/login" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from(format!(
                                                "<!DOCTYPE html><html><body><p>login: {posted}</p></body></html>"
                                            )),
                                        ),
                                        "/prevent" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body>\
                                                <form action=\"/search\" method=\"get\">\
                                                <input id=\"q\" name=\"q\" value=\"x\" \
                                                style=\"width: 200px; height: 20px; background-color: #ff0000;\">\
                                                </form>\
                                                <script>document.querySelector('form').addEventListener('submit', function (e) { e.preventDefault(); });</script>\
                                                </body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/anchorpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p><a href=\"/target\">go there</a></p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/target" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p>arrived</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/locpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p>before</p><script>location.href = '/target';</script></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/fetchpage" => (
                                            StatusCode::OK,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p id=\"s\">initial</p><script>fetch('/api').then(function (r) { return r.json(); }).then(function (j) { document.getElementById('s').textContent = j.msg; });</script></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                        "/api" => (
                                            StatusCode::OK,
                                            vec![(
                                                "content-type".into(),
                                                "application/json".into(),
                                            )],
                                            Bytes::from_static(br#"{"msg":"from api"}"#.as_ref()),
                                        ),
                                        _ => (
                                            StatusCode::NOT_FOUND,
                                            vec![],
                                            Bytes::from_static(
                                                b"<!DOCTYPE html><html><body><p>not here</p></body></html>"
                                                    .as_ref(),
                                            ),
                                        ),
                                    };
                                    let len = body.len();
                                    let mut builder =
                                        Response::builder().status(status).header("content-length", len);
                                    for (name, value) in headers {
                                        builder = builder.header(name, value);
                                    }
                                    Ok::<_, Infallible>(
                                        builder.body(Full::new(body)).expect("valid response"),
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
fn external_stylesheet_applies_background() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/styled", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    let painted_red = session.display_list().items.iter().any(|item| {
        matches!(item, DisplayItem::Rect { color, .. }
            if *color == Color { r: 255, g: 0, b: 0, a: 255 })
    });
    assert!(painted_red, "external stylesheet must reach the cascade");
}

#[test]
fn external_script_executes_instead_of_aborting_session() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/scripted-ext", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        session.script_errors().is_empty(),
        "{:?}",
        session.script_errors()
    );
    assert!(
        page_texts(&session).iter().any(|t| t == "external loaded"),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn external_script_blocked_by_response_csp() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/csp-ext", server.base), VIEWPORT).expect("load");
    let texts = page_texts(&session);
    assert!(texts.iter().any(|t| t == "initial"), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "external loaded"), "{texts:?}");
    assert!(
        session
            .load_errors()
            .iter()
            .any(|e| e.contains("blocked by CSP")),
        "{:?}",
        session.load_errors()
    );
}

#[test]
fn network_image_reaches_display_list() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/imgpage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        session
            .display_list()
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Image { .. })),
        "network image must reach the display list through the loader resolver"
    );
}

#[test]
fn network_jpeg_image_reaches_display_list() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/jpegpage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        session
            .display_list()
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Image { .. })),
        "a JPEG subresource must decode and reach the display list (ADR-0066)"
    );
}

#[test]
fn cookies_round_trip_through_shared_jar() {
    let server = Router::start();
    let jar = Arc::new(CookieJar::new(None));
    let _set =
        PageSession::load_url_with_jar(&format!("{}/set", server.base), VIEWPORT, Arc::clone(&jar))
            .expect("load /set");
    assert_eq!(jar.len().expect("jar len"), 1);
    let whoami = PageSession::load_url_with_jar(
        &format!("{}/whoami", server.base),
        VIEWPORT,
        Arc::clone(&jar),
    )
    .expect("load /whoami");
    assert!(
        page_texts(&whoami)
            .iter()
            .any(|t| t.contains("cookie: yes")),
        "{:?}",
        page_texts(&whoami)
    );
}

#[test]
fn anchor_click_navigates_to_target() {
    let server = Router::start();
    let mut session =
        PageSession::load_url(&format!("{}/anchorpage", server.base), VIEWPORT).expect("load");
    let anchor = find_by_tag(&session, "a");
    click_center(&mut session, anchor);
    assert_eq!(
        session.url(),
        Some(format!("{}/target", server.base).as_str())
    );
    assert!(
        page_texts(&session).iter().any(|t| t.contains("arrived")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn location_assignment_during_load_follows_navigation() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/locpage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.url(),
        Some(format!("{}/target", server.base).as_str())
    );
    assert!(
        page_texts(&session).iter().any(|t| t.contains("arrived")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn script_fetch_json_round_trip() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/fetchpage", server.base), VIEWPORT).expect("load");
    assert!(
        session.script_errors().is_empty(),
        "{:?}",
        session.script_errors()
    );
    assert!(
        page_texts(&session).iter().any(|t| t == "from api"),
        "{:?}",
        page_texts(&session)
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

fn find_by_tag(session: &PageSession, tag: &str) -> rustium_dom::NodeId {
    let tree = session.state().borrow().tree.clone();
    tree.descendants(tree.document())
        .find(|&node| {
            tree.element(node)
                .is_some_and(|element| element.local_name == tag)
        })
        .unwrap_or_else(|| panic!("{tag} exists"))
}

fn click_center(session: &mut PageSession, node: rustium_dom::NodeId) {
    let rect = session
        .display_list()
        .hits
        .rects
        .iter()
        .find(|rect| rect.node == node)
        .copied()
        .expect("hit rect");
    session
        .click_at(rect.x + 1.0, rect.y + 1.0, VIEWPORT)
        .expect("click");
}

#[test]
fn form_get_submit_via_enter_navigates_with_encoded_query() {
    let server = Router::start();
    let mut session =
        PageSession::load_url(&format!("{}/formpage", server.base), VIEWPORT).expect("load");
    let input = find_by_tag(&session, "input");
    click_center(&mut session, input);
    session.key_at("Enter", VIEWPORT).expect("enter");
    assert_eq!(
        session.url(),
        Some(format!("{}/search?q=rust+lang%26co", server.base).as_str())
    );
    assert!(
        page_texts(&session)
            .iter()
            .any(|t| t.contains("query: q=rust+lang%26co")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn form_post_submit_sends_encoded_body() {
    let server = Router::start();
    let mut session =
        PageSession::load_url(&format!("{}/loginpage", server.base), VIEWPORT).expect("load");
    let button = find_by_tag(&session, "button");
    click_center(&mut session, button);
    assert_eq!(
        session.url(),
        Some(format!("{}/login", server.base).as_str())
    );
    assert!(
        page_texts(&session)
            .iter()
            .any(|t| t.contains("login: user=a&pass=b")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn submit_prevent_default_blocks_navigation() {
    let server = Router::start();
    let mut session =
        PageSession::load_url(&format!("{}/prevent", server.base), VIEWPORT).expect("load");
    let input = find_by_tag(&session, "input");
    click_center(&mut session, input);
    session.key_at("Enter", VIEWPORT).expect("enter");
    assert_eq!(
        session.url(),
        Some(format!("{}/prevent", server.base).as_str())
    );
}

#[test]
fn navigation_header_charset_decodes_windows_1251() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/cp1251-header", server.base), VIEWPORT).expect("load");
    assert!(
        page_texts(&session).iter().any(|t| t.contains("Привет")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn navigation_meta_charset_decodes_windows_1251() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/cp1251-meta", server.base), VIEWPORT).expect("load");
    assert!(
        page_texts(&session).iter().any(|t| t.contains("Привет")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn base_href_retargets_subresource_resolution() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/basepage", server.base), VIEWPORT).expect("load");
    assert!(
        page_texts(&session)
            .iter()
            .any(|t| t.contains("base loaded")),
        "{:?}",
        page_texts(&session)
    );
}

#[test]
fn base_href_retargets_anchor_navigation() {
    let server = Router::start();
    let mut session =
        PageSession::load_url(&format!("{}/baseanchor", server.base), VIEWPORT).expect("load");
    let anchor = find_by_tag(&session, "a");
    click_center(&mut session, anchor);
    assert_eq!(
        session.url(),
        Some(format!("{}/other/target", server.base).as_str())
    );
    assert!(
        page_texts(&session)
            .iter()
            .any(|t| t.contains("arrived via base")),
        "{:?}",
        page_texts(&session)
    );
}

fn painted_color(session: &PageSession, color: Color) -> bool {
    session
        .display_list()
        .items
        .iter()
        .any(|item| matches!(item, DisplayItem::Rect { color: painted, .. } if *painted == color))
}

#[test]
fn css_import_chain_resolves_relative_to_each_sheet() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/importpage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        painted_color(
            &session,
            Color {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            }
        ),
        "deep imported sheet must reach the cascade"
    );
}

#[test]
fn css_import_rules_precede_importing_sheet_rules() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/importorder", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        painted_color(
            &session,
            Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            }
        ),
        "importing sheet's later rule must win over the imported one"
    );
}

#[test]
fn css_import_cycle_is_diagnostic_not_hang() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/cyclepage", server.base), VIEWPORT).expect("load");
    assert!(
        session
            .load_errors()
            .iter()
            .any(|error| error.contains("cyclic")),
        "{:?}",
        session.load_errors()
    );
    assert!(
        painted_color(
            &session,
            Color {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            }
        ),
        "cyclic sheet's own rules must still apply"
    );
}

#[test]
fn module_script_with_import_executes() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/modulepage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert_eq!(
        session.script_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.script_errors()
    );
    assert!(
        page_texts(&session)
            .iter()
            .any(|t| t.contains("module executed")),
        "the module graph must execute and mutate the DOM: {:?}",
        page_texts(&session)
    );
}

#[test]
fn push_state_updates_url_without_navigation() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/pushpage", server.base), VIEWPORT).expect("load");
    // The load-time push is applied to the reported URL without a
    // second fetch (the page text comes from the same document).
    assert_eq!(
        session.url(),
        Some(format!("{}/pushed", server.base).as_str())
    );
    let texts = page_texts(&session);
    assert!(
        texts
            .iter()
            .any(|t| t.contains("pushed") && t.contains("/pushed")),
        "{texts:?}"
    );
}

#[test]
fn local_storage_survives_navigation_but_session_storage_does_not() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/storage1", server.base), VIEWPORT).expect("load");
    // storage1 queues a location assignment; the session follows it.
    assert_eq!(
        session.url(),
        Some(format!("{}/storage2", server.base).as_str())
    );
    let texts = page_texts(&session);
    assert!(
        texts.iter().any(|t| t.contains("local=kept")),
        "localStorage must survive: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("session=null")),
        "sessionStorage must be cleared by navigation: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("history=2")),
        "history.length must count navigations: {texts:?}"
    );
}

#[test]
fn media_block_rules_apply_by_viewport() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/mediapage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        painted_color(
            &session,
            Color {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            }
        ),
        "min-width media rule must apply at 320px viewport"
    );
    assert!(
        !painted_color(
            &session,
            Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            }
        ),
        "max-width media rule must not apply at 320px viewport"
    );
}

#[test]
fn print_stylesheet_link_is_not_applied_or_fetched() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/medialinkpage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        !painted_color(
            &session,
            Color {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            }
        ),
        "print stylesheet must not apply on screen"
    );
}

#[test]
fn conditioned_imports_respect_medium() {
    let server = Router::start();
    let session =
        PageSession::load_url(&format!("{}/importmediapage", server.base), VIEWPORT).expect("load");
    assert_eq!(
        session.load_errors(),
        Vec::<String>::new(),
        "{:?}",
        session.load_errors()
    );
    assert!(
        painted_color(
            &session,
            Color {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            }
        ),
        "screen-conditioned import must apply"
    );
    assert!(
        !painted_color(
            &session,
            Color {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            }
        ),
        "print-conditioned import must not apply"
    );
}
