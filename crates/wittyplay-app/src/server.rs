// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The app's page and what it asks for. It listens on this computer only, and answers only the
//! window the app opened with the one-time address: other programs and other sites open in a browser
//! can't reach it. It is the host side of the view bridge (module API 7, `docs/VIEWS.md` in the SDK):
//! the page in the window holds the bridge and asks this for each call a view makes, as the owner.

use crate::{browse, core::Core, core::owner};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::SocketAddr, sync::Arc};
use witty_api::Problem;

/// The running page.
#[derive(Debug)]
pub struct Server {
    /// Where the window opens it. It holds a key, so it isn't for anyone else.
    pub url: String,
    /// The host and port, such as `127.0.0.1:1234`.
    pub address: String,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    /// Stops it.
    pub fn stop(&self) {
        self.task.abort();
    }
}

/// What a request is answered from.
#[derive(Debug)]
pub struct Door {
    /// `127.0.0.1:1234`
    host: String,
    /// In the address the window is first given.
    key: String,
    /// In the cookie it gets for it.
    cookie: String,
    /// In the address of every view, which can't have the cookie.
    views: String,
    core: Arc<Core>,
}

impl Door {
    /// A door for a core, on the address `host` (`127.0.0.1:1234`).
    pub fn new(core: Arc<Core>, host: String) -> Arc<Self> {
        let [key, cookie, views] = [(); 3].map(|()| witty_hostkit::secret());
        Arc::new(Self { host, key, cookie, views, core })
    }

    /// The address the window opens, which holds the key.
    pub fn url(&self) -> String {
        format!("http://{}/?key={}", self.host, self.key)
    }

    /// The cookie the window gets after it opens that address, as a header's value.
    pub fn cookie(&self) -> String {
        format!("{}={}", self.cookie_name(), self.cookie)
    }

    fn cookie_name(&self) -> String {
        format!("wittyplay-app-{}", self.host.rsplit(':').next().unwrap_or_default())
    }
}

type Shared = State<Arc<Door>>;

/// Starts the page on a port of this computer, or any free one for 0.
pub async fn serve(core: Arc<Core>, port: u16) -> std::io::Result<Server> {
    let l = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
    let address = l.local_addr()?.to_string();
    let door = Door::new(core, address.clone());
    let url = door.url();
    let app = router(door);
    let task = tokio::spawn(async move { drop(axum::serve(l, app).await) });
    Ok(Server { url, address, task })
}

/// The page's routes.
pub fn router(door: Arc<Door>) -> Router {
    let own = Router::new()
        .route("/", get(|| async { page("text/html; charset=utf-8", include_str!("../shell/index.html")) }))
        .route("/shell.js", get(|| async { page("text/javascript; charset=utf-8", include_str!("../shell/shell.js")) }))
        .route("/shell.css", get(|| async { page("text/css; charset=utf-8", include_str!("../shell/shell.css")) }))
        .route("/_app/state", get(state))
        .route("/_app/browse", get(browse_folder))
        .route("/_app/folders", put(set_folders))
        .route("/_app/call", post(call))
        .route("/_app/call/raw", post(call_raw))
        .route("/_app/storage", post(storage))
        .route("/_app/settings", post(settings))
        .route("/_app/image", post(image))
        .route("/_app/socket", post(socket_url))
        .route("/_app/media", post(media_url))
        .route("/_app/save", post(save))
        .layer(middleware::from_fn_with_state(door.clone(), admit));
    // A view has no cookie, so an address for a socket, a stream or a picture holds a ticket that is
    // good for that one thing.
    own.route("/api/items/{id}/image", get(picture))
        .route("/api/items/{id}/motion", get(motion))
        .route("/api/socket/{operation}", get(socket))
        .route("/api/media/{operation}", get(media))
        .route("/view/{key}/{name}/{*file}", get(view))
        .layer(middleware::from_fn_with_state(door.clone(), here))
        .with_state(door)
}

/// Refuses a request that was sent to another name, as one is when a site points its own name at
/// this computer.
async fn here(State(d): Shared, r: Request, next: Next) -> Response {
    if r.headers().get(header::HOST).is_none_or(|h| h.as_bytes() != d.host.as_bytes()) {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    next.run(r).await
}

/// Lets in only the window that opened the address with the key.
async fn admit(State(d): Shared, r: Request, next: Next) -> Response {
    if r.uri().path() == "/" && r.uri().query() == Some(&format!("key={}", d.key)) {
        let cookie = format!("{}; Path=/; HttpOnly; SameSite=Strict", d.cookie());
        return (StatusCode::SEE_OTHER, [(header::LOCATION, "/".to_owned()), (header::SET_COOKIE, cookie)]).into_response();
    }
    let want = d.cookie();
    let known = r.headers().get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split("; ")).any(|c| c == want);
    let ours = r.method() == Method::GET || r.headers().get(header::ORIGIN).is_some_and(|o| *o == *format!("http://{}", d.host));
    if !known || !ours {
        return (StatusCode::UNAUTHORIZED, "This address is for the WittyPlay window.").into_response();
    }
    next.run(r).await
}

fn page(kind: &'static str, text: &'static str) -> Response {
    let csp = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
    let h = [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_SECURITY_POLICY, csp),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    (h, text).into_response()
}

/// A failure the page shows.
struct Failed(Problem);

impl From<Problem> for Failed {
    fn from(p: Problem) -> Self {
        Self(p)
    }
}

impl From<crate::core::Error> for Failed {
    fn from(e: crate::core::Error) -> Self {
        use crate::core::Error;
        Self(match e {
            Error::Chosen(why) => Problem::mismatch(why),
            other => Problem::new(500, "WM5010", "WittyPlay couldn't do that", other.to_string()),
        })
    }
}

impl IntoResponse for Failed {
    fn into_response(self) -> Response {
        self.0.into_response()
    }
}

type Answer = Result<Json<Value>, Failed>;

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

async fn state(State(d): Shared) -> Json<Value> {
    let mut s = d.core.state();
    s["viewKey"] = json!(d.views);
    Json(s)
}

async fn browse_folder(Query(q): Query<BTreeMap<String, String>>) -> Answer {
    let path = q.get("path").map_or("", String::as_str);
    if path.is_empty() {
        return Ok(Json(browse::places(&env)));
    }
    browse::folder(path, q.get("hidden").is_some_and(|h| h == "1")).map(Json).map_err(|why| Failed(Problem::mismatch(why)))
}

#[derive(Deserialize)]
struct Folders {
    folders: Vec<String>,
}

async fn set_folders(State(d): Shared, Json(f): Json<Folders>) -> Answer {
    d.core.set_folders(&f.folders).await?;
    Ok(Json(d.core.state()))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Call {
    /// An operationId, with what goes in its path and query.
    operation: String,
    path: Value,
    query: BTreeMap<String, Value>,
    body: Value,
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

async fn call(State(d): Shared, Json(c): Json<Call>) -> Result<Response, Failed> {
    let h = d.core.running()?;
    let (method, uri) = address(&h, &c)?;
    let body = if c.body.is_null() { Body::empty() } else { Body::from(c.body.to_string()) };
    let r = axum::http::Request::builder().method(method.as_str()).uri(uri).header(header::CONTENT_TYPE, "application/json").body(body);
    answer(&h, r.map_err(|e| Problem::mismatch(e.to_string()))?).await
}

/// What the bridge's `call` sends when its body is bytes: the body is the request's, streamed as it
/// comes, and the rest is in the address, as JSON.
async fn call_raw(State(d): Shared, Query(q): Query<BTreeMap<String, String>>, body: Body) -> Result<Response, Failed> {
    let h = d.core.running()?;
    let json = |k: &str| q.get(k).map(|v| serde_json::from_str::<Value>(v)).transpose().map_err(|e| Problem::mismatch(format!("{k}: {e}")));
    let c = Call {
        operation: q.get("operation").cloned().unwrap_or_default(),
        path: json("path")?.unwrap_or(Value::Null),
        query: serde_json::from_value(json("query")?.unwrap_or(Value::Null)).unwrap_or_default(),
        body: Value::Null,
    };
    let (method, uri) = address(&h, &c)?;
    let r =
        axum::http::Request::builder().method(method.as_str()).uri(uri).header(header::CONTENT_TYPE, "application/octet-stream").body(body);
    answer(&h, r.map_err(|e| Problem::mismatch(e.to_string()))?).await
}

/// The method and address of a call: of an operation, with its path and query filled in.
fn address(h: &witty_host::WittyHost, c: &Call) -> Result<(String, String), Problem> {
    let op = h.routes().and_then(|r| r.named(&c.operation));
    let op = op.ok_or_else(|| Problem::new(404, "WM3007", "There is no such operation", c.operation.clone()))?;
    let mut uri = op.path.clone();
    for p in &op.params {
        if let Some(v) = c.path.get(&p.name) {
            uri = uri.replace(&format!("{{{}}}", p.name), &witty_api::rt::escape(&plain(v)));
        }
    }
    for (i, (k, v)) in c.query.iter().enumerate() {
        uri += &format!("{}{}={}", if i == 0 { '?' } else { '&' }, witty_api::rt::escape(k), witty_api::rt::escape(&plain(v)));
    }
    Ok((op.method.clone(), uri))
}

/// Makes a call as the owner, and tells what came of it: `{status, type, body}` as JSON. A route
/// that answers bytes (images, audio, video, octet-stream) is passed on as it is, with its own content
/// type, so the page gives the view an `ArrayBuffer`.
async fn answer(h: &witty_host::WittyHost, r: axum::http::Request<Body>) -> Result<Response, Failed> {
    let a = h.request(Some(&owner()), r).await?;
    let status = a.status().as_u16();
    let kind = a.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let b = to_bytes(a.into_body(), witty_api::rt::MAX_BODY).await.map_err(|e| Problem::unreachable(e.to_string()))?;
    if status < 400 && witty_schemas::is_binary_type(&kind) {
        return Ok(([(header::CONTENT_TYPE, kind)], b).into_response());
    }
    let body = serde_json::from_slice(&b).unwrap_or_else(|_| match std::str::from_utf8(&b) {
        Ok("") => Value::Null,
        Ok(s) => s.into(),
        Err(_) => format!("{} bytes", b.len()).into(),
    });
    Ok(Json(json!({"status": status, "type": kind, "body": body})).into_response())
}

#[derive(Deserialize)]
struct Keep {
    view: String,
    op: String,
    key: Option<String>,
    value: Option<Value>,
}

/// A view's `storage`: what it keeps on this computer, for the owner.
async fn storage(State(d): Shared, Json(k): Json<Keep>) -> Answer {
    let key = || match k.key.as_deref() {
        Some(key) if (1..=128).contains(&key.chars().count()) => Ok(key.to_owned()),
        _ => Err(Problem::mismatch("key is 1 to 128 characters")),
    };
    if !d.core.manifest().views.contains_key(&k.view) {
        return Err(Problem::mismatch(format!("there is no view {:?}", k.view)).into());
    }
    let out = d.core.keep(&k.view, |mine| {
        Ok(match k.op.as_str() {
            "get" => mine.get(&key()?).map_or_else(|| json!({}), |v| json!({ "value": v })),
            "set" => {
                let (key, value) = (key()?, k.value.clone().unwrap_or(Value::Null));
                witty_schemas::storage_fits(mine, &key, &value).map_err(|why| {
                    Problem::new(413, "WM4021", "The view's storage is full", why).fix("Remove what the view no longer needs.")
                })?;
                mine.insert(key, value);
                json!({})
            }
            "remove" => {
                mine.remove(&key()?);
                json!({})
            }
            "keys" => json!({ "keys": mine.keys().collect::<Vec<_>>() }),
            op => return Err(Problem::mismatch(format!("there is no storage call {op:?}"))),
        })
    })?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct ViewSettings {
    values: Option<BTreeMap<String, Value>>,
}

/// A view's `settings.get` and `settings.save`: what the owner has set for themselves.
async fn settings(State(d): Shared, Json(s): Json<ViewSettings>) -> Answer {
    let h = d.core.running()?;
    if let Some(values) = s.values {
        h.set_person_settings(owner().id, values)?;
    }
    Ok(Json(json!({ "values": h.person_settings(owner().id) })))
}

#[derive(Deserialize)]
struct Picture {
    item: String,
    kind: Option<String>,
    width: Option<i64>,
}

fn base(d: &Door) -> String {
    format!("http://{}", d.host)
}

/// What a view's `image` asks for: an address that shows the item's picture.
async fn image(State(d): Shared, Json(p): Json<Picture>) -> Answer {
    let host = d.core.running()?;
    let url = match p.kind.as_deref() {
        // The clip has no width, so it is ignored.
        Some("motion") => host.motion_url(&base(&d), &owner(), &p.item)?,
        kind => host.image_url(&base(&d), &owner(), &p.item, kind.unwrap_or("poster"), p.width)?,
    };
    Ok(Json(json!({ "url": url })))
}

#[derive(Deserialize)]
struct Wanted {
    view: String,
    #[serde(rename = "operationId")]
    operation: String,
    #[serde(default)]
    path: BTreeMap<String, Value>,
    #[serde(default)]
    query: BTreeMap<String, Value>,
}

impl Wanted {
    fn into_host(self) -> witty_host::SocketWanted {
        let text = |m: BTreeMap<String, Value>| m.into_iter().map(|(k, v)| (k, plain(&v))).collect();
        witty_host::SocketWanted { view: self.view, operation: self.operation, path: text(self.path), query: text(self.query) }
    }
}

/// What a view's `socket` asks for: an address to open a WebSocket to one of the module's routes.
async fn socket_url(State(d): Shared, Json(w): Json<Wanted>) -> Answer {
    let url = d.core.running()?.socket_url(&base(&d), &owner(), &w.into_host())?;
    Ok(Json(json!({ "url": url })))
}

/// What a view's `media` asks for: an address to play a route of the module from.
async fn media_url(State(d): Shared, Json(w): Json<Wanted>) -> Answer {
    let url = d.core.running()?.media_url(&base(&d), &owner(), &w.into_host())?;
    Ok(Json(json!({ "url": url })))
}

/// A view's media: the module's route, streamed with the request's Range. The address's ticket is
/// what lets a view in.
async fn media(State(d): Shared, Path(operation): Path<String>, Query(q): Query<BTreeMap<String, String>>, h: HeaderMap) -> Response {
    let Ok(host) = d.core.running() else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    match host.serve_media(q.get("ticket").map_or("", String::as_str), &operation, None, &h).await {
        Ok(a) => a,
        Err(p) => p.into_response(),
    }
}

/// A view's WebSocket. A view has no cookie, so the address's ticket is what lets it in. A page of
/// another site may not open it: the browser says where the page came from, and a view says `null`.
async fn socket(
    State(d): Shared,
    Path(operation): Path<String>,
    Query(q): Query<BTreeMap<String, String>>,
    h: HeaderMap,
    ws: Result<axum::extract::ws::WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Response {
    let origin = h.get(header::ORIGIN).and_then(|o| o.to_str().ok());
    if origin.is_some_and(|o| o != "null" && o != base(&d)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(ws) = ws else { return StatusCode::BAD_REQUEST.into_response() };
    let Ok(host) = d.core.running() else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    host.accept_socket(ws, &operation, q.get("ticket").map_or("", String::as_str), None).await
}

/// A picture, for whoever holds its ticket.
async fn picture(State(d): Shared, Path(id): Path<String>, Query(q): Query<BTreeMap<String, String>>) -> Response {
    let found = d.core.host().and_then(|h| h.picture(&id, q.get("ticket").map_or("", String::as_str)).ok());
    let Some((kind, bytes)) = found else { return StatusCode::NOT_FOUND.into_response() };
    let h = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "private, max-age=60"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    ];
    (h, bytes).into_response()
}

/// An item's motion clip, for whoever holds its ticket.
async fn motion(State(d): Shared, Path(id): Path<String>, Query(q): Query<BTreeMap<String, String>>) -> Response {
    let found = d.core.host().and_then(|h| h.motion(&id, q.get("ticket").map_or("", String::as_str)).ok());
    let Some((kind, bytes)) = found else { return StatusCode::NOT_FOUND.into_response() };
    let h = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "private, max-age=60"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox"),
    ];
    (h, bytes).into_response()
}

/// Whether a file name is one that a view may save: a name with no folder, as the bridge's `save` says.
pub fn save_name_ok(name: &str) -> bool {
    let n = name.chars().count();
    (1..=120).contains(&n) && name != "." && name != ".." && !name.chars().any(|c| "/\\:*?\"<>|".contains(c) || c.is_control())
}

/// A view's `save`: the file goes in the person's Downloads folder, under its name, or under a name
/// with a number added when there is one already. Nothing is overwritten.
async fn save(State(d): Shared, Query(q): Query<BTreeMap<String, String>>, body: Body) -> Answer {
    let name = q.get("name").map_or("", String::as_str);
    if !save_name_ok(name) {
        return Err(Problem::mismatch("the name has to be a file name with no folder, at most 120 characters").into());
    }
    let bytes = to_bytes(body, 64 << 20).await.map_err(|_| Problem::mismatch("the file is more than 64 MB"))?;
    let dir = d.core.settings().downloads.clone();
    let name = name.to_owned();
    let saved = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        use std::io::Write;
        std::fs::create_dir_all(&dir)?;
        let path = std::path::Path::new(&name);
        let (stem, ext) = (
            path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            path.extension().map(|e| format!(".{}", e.to_string_lossy())),
        );
        for n in 0..1000 {
            let file = if n == 0 { name.clone() } else { format!("{stem} ({n}){}", ext.clone().unwrap_or_default()) };
            match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&file)) {
                Ok(mut f) => {
                    f.write_all(&bytes)?;
                    return Ok(file);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::other("too many files with that name"))
    })
    .await
    .map_err(|e| Problem::unreachable(e.to_string()))?
    .map_err(|e| Problem::new(400, "WM6008", "The file can't be written", e.to_string()))?;
    Ok(Json(json!({ "saved": true, "name": saved })))
}

/// A file of a view. The view runs in a frame with no origin of its own, so it has no cookie: the key
/// in the address is what lets it in, and it can reach nothing but its own files.
async fn view(State(d): Shared, Path((key, name, file)): Path<(String, String, String)>) -> Response {
    let none = || StatusCode::NOT_FOUND.into_response();
    if key != d.views {
        return none();
    }
    let m = d.core.manifest();
    let Some(v) = m.views.get(&name) else { return none() };
    let Ok(root) = d.core.module_dir().join(&v.root).canonicalize() else { return none() };
    let Some(path) = root.join(&file).canonicalize().ok().filter(|f| f.starts_with(&root) && f.is_file()) else { return none() };
    let Ok(bytes) = std::fs::read(&path) else { return none() };
    let own = format!("http://{}/view/{key}/{name}/", d.host);
    let pictures = format!("http://{}/api/items/", d.host);
    let media = format!("http://{}/api/media/", d.host);
    let outside: String = v.images.iter().map(|h| format!(" {h}")).collect();
    // The frame has no origin of its own (`sandbox` without allow-same-origin), may run scripts and may
    // lock the pointer for a game; it reaches the page's own files, the module's pictures, media and
    // sockets by ticketed address, and nothing else.
    let csp = format!(
        "sandbox allow-scripts allow-pointer-lock; default-src 'none'; script-src {own} 'wasm-unsafe-eval'; style-src {own} 'unsafe-inline'; img-src {own} {pictures} {media}{outside} data: blob:; font-src {own}; media-src {own} {pictures} {media} blob:; connect-src ws://{}/api/socket/; worker-src blob:; frame-ancestors http://{}",
        d.host, d.host
    );
    let kind = match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    };
    let mut r = (StatusCode::OK, bytes).into_response();
    let headers = r.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // Scripts of a frame with no origin are fetched as from a stranger.
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    if let Ok(c) = csp.parse() {
        headers.insert(header::CONTENT_SECURITY_POLICY, c);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names a view may save are those with no folder in them.
    #[test]
    fn saved_names_have_no_folder() {
        for ok in ["save.png", "a b (2).sav", "x"] {
            assert!(save_name_ok(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "c:x", "a?b", "tab\there", &"x".repeat(121)] {
            assert!(!save_name_ok(bad), "{bad:?}");
        }
    }
}
