//! Where the app's network requests end up under the harness. API and README requests (`cam_core`, ureq) go to a
//! local HTTP server, image requests (gpui's HTTP client) are answered in process. Both serve the fixture responses of
//! the scene that is running and record every request, so a report can name the ones no fixture answered.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use gpui_kit::http_client::http::HeaderValue;
use gpui_kit::http_client::{AsyncBody, HttpClient, Request, Response, Url};

/// One canned response.
#[derive(Clone)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(value: &impl serde::Serialize) -> Self {
        Self { status: 200, content_type: "application/json", body: serde_json::to_vec(value).unwrap() }
    }

    /// `data` in the `{status, message, data}` envelope most endpoints answer with.
    pub fn envelope(data: &impl serde::Serialize) -> Self {
        Self::json(&serde_json::json!({ "status": true, "message": "", "data": data }))
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self { status: 200, content_type: "text/plain; charset=utf-8", body: text.into().into_bytes() }
    }

    pub fn png(bytes: Vec<u8>) -> Self {
        Self { status: 200, content_type: "image/png", body: bytes }
    }

    /// A 404 the fixture means: the resource doesn't exist (an addon without a banner, say).
    pub fn missing() -> Self {
        Self { status: 404, content_type: "text/plain", body: Vec::new() }
    }

    /// A failed request: `status` with the `{status: false, message}` body the server sends on errors.
    pub fn error(status: u16, message: &str) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: serde_json::to_vec(&serde_json::json!({ "status": false, "message": message })).unwrap(),
        }
    }

    fn not_found(key: &str) -> Self {
        let message = format!("the harness has no fixture for {key}");
        Self {
            status: 404,
            content_type: "application/json",
            body: serde_json::to_vec(&serde_json::json!({ "status": false, "message": message })).unwrap(),
        }
    }
}

#[derive(Default)]
struct Table {
    replies: HashMap<String, Reply>,
    /// `METHOD target` of every request, in order, and whether a fixture answered it.
    log: Vec<(String, bool)>,
}

/// The fixture responses of the running scene, keyed `METHOD target`. The target is the path of an API or README
/// request (`GET /addons`, `GET /raw/owner/repo/refs/heads/main/README.md`) and the full URL of an image request. A
/// target with a query string (`GET /latest_application_release?channel=beta`) answers only that query and wins over
/// the bare path.
#[derive(Clone, Default)]
pub struct Routes(Arc<Mutex<Table>>);

impl Routes {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Drops every reply and the request log, for the next scene.
    pub fn clear(&self) {
        *self.table() = Table::default();
    }

    pub fn insert(&self, method: &str, target: &str, reply: Reply) {
        self.table().replies.insert(format!("{method} {target}"), reply);
    }

    /// Requests no fixture answered since the last [`Self::clear`], each once.
    pub fn misses(&self) -> Vec<String> {
        let mut misses: Vec<String> = Vec::new();
        for (key, hit) in &self.table().log {
            if !hit && !misses.contains(key) {
                misses.push(key.clone());
            }
        }
        misses
    }

    fn answer(&self, method: &str, target: &str) -> Reply {
        let path = target.split('?').next().unwrap_or(target);
        let mut table = self.table();
        let exact = format!("{method} {target}");
        let (key, reply) = match table.replies.get(&exact).cloned() {
            Some(reply) => (exact, Some(reply)),
            None => {
                let key = format!("{method} {path}");
                let reply = table.replies.get(&key).cloned();
                (key, reply)
            }
        };
        table.log.push((key.clone(), reply.is_some()));
        reply.unwrap_or_else(|| Reply::not_found(&key))
    }
}

/// The process-wide routes. The API hosts can only be redirected once per process, so every app the harness starts
/// shares one server and swaps its fixtures.
pub fn routes() -> Routes {
    static ROUTES: OnceLock<Routes> = OnceLock::new();
    ROUTES
        .get_or_init(|| {
            let routes = Routes::default();
            let base = serve(routes.clone());
            cam_core::api::redirect_hosts(base.clone(), format!("{base}/raw"));
            routes
        })
        .clone()
}

/// Starts the local server on a free port and returns its base URL.
fn serve(routes: Routes) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the fixture server");
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::Builder::new()
        .name("fixture-server".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let routes = routes.clone();
                std::thread::spawn(move || {
                    if let Err(e) = handle(stream, &routes) {
                        eprintln!("fixture server: {e}");
                    }
                });
            }
        })
        .unwrap();
    base
}

/// Reads one HTTP/1.1 request and answers it, then closes the connection.
fn handle(stream: TcpStream, routes: &Routes) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("GET").to_owned(), parts.next().unwrap_or("/").to_owned());
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;

    let reply = routes.answer(&method, &target);
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.status,
        reply.content_type,
        reply.body.len()
    )?;
    stream.write_all(&reply.body)?;
    stream.flush()
}

/// gpui's HTTP client under the harness: answers image requests from the routes, without a thread or a socket, so
/// images are in place as soon as the dispatcher runs.
pub struct FixtureHttpClient {
    routes: Routes,
}

impl FixtureHttpClient {
    pub fn new(routes: Routes) -> Arc<Self> {
        Arc::new(Self { routes })
    }
}

impl HttpClient for FixtureHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        req: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Response<AsyncBody>>> + Send + 'static>> {
        let reply = self.routes.answer(req.method().as_str(), &req.uri().to_string());
        Box::pin(async move {
            Ok(Response::builder()
                .status(reply.status)
                .header("Content-Type", reply.content_type)
                .body(AsyncBody::from(reply.body))?)
        })
    }
}
