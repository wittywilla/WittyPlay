//! The one door to the network. Sources never open a connection themselves: they hand a
//! [`Request`] to an [`Http`], which the module fills in with a client that goes through the host's
//! egress proxy (`HTTPS_PROXY`). Tests fill it in with fixtures ([`mock::MockHttp`]).

use crate::ctx::Ctx;

/// A request to a web address.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// `GET` or `POST`.
    pub method: String,
    /// The whole address, with its query.
    pub url: String,
    /// Header names and values, in the order set.
    pub headers: Vec<(String, String)>,
    /// The body of a POST.
    pub body: Vec<u8>,
}

impl Request {
    /// A GET.
    pub fn get(url: impl Into<String>) -> Request {
        Request { method: "GET".into(), url: url.into(), ..Default::default() }
    }

    /// A POST with a body.
    pub fn post(url: impl Into<String>, body: impl Into<Vec<u8>>) -> Request {
        Request { method: "POST".into(), url: url.into(), body: body.into(), ..Default::default() }
    }

    /// Sets a header, replacing one of the same name.
    pub fn set_header(&mut self, name: &str, value: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_string(), value.to_string()));
    }

    /// A header's value, or "".
    pub fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).unwrap_or("")
    }
}

/// An answer. `body` is cut at the cap the request was sent with.
#[derive(Debug, Clone, Default)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// Header names and values.
    pub headers: Vec<(String, String)>,
    /// The body, at most as long as the cap.
    pub body: Vec<u8>,
}

impl Response {
    /// An answer with a status and a body.
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Response {
        Response { status, headers: Vec::new(), body: body.into() }
    }

    /// A header's value, or "".
    pub fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    /// Adds a header (builder style).
    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// The status as the Go printed it: `429 Too Many Requests`.
    pub fn status_line(&self) -> String {
        format!("{} {}", self.status, reason(self.status))
    }
}

/// The standard words for a status.
pub fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        410 => "Gone",
        420 => "",
        429 => "Too Many Requests",
        430 => "",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// Sends a request and gives back the answer. An implementation must:
///
/// * stop reading the body at `max_body` bytes (the rest is dropped, with no error);
/// * give up when `ctx` is cancelled or past its deadline;
/// * not follow a redirect to anything but a web address;
/// * return the transport's failure as a string (the client strips it of anything secret).
pub trait Http: Send + Sync {
    /// Sends `req`.
    fn send(&self, ctx: &Ctx, req: &Request, max_body: usize) -> Result<Response, String>;
}

/// A fixture network for tests.
pub mod mock {
    use super::*;
    use std::sync::Mutex;

    type Handler = dyn Fn(&Request) -> Response + Send + Sync;

    /// Answers requests from a closure and remembers what it was asked.
    pub struct MockHttp {
        handler: Box<Handler>,
        /// Every request seen, in order.
        pub seen: Mutex<Vec<Request>>,
        /// While set, every request fails as if the host were down.
        pub down: std::sync::atomic::AtomicBool,
    }

    impl MockHttp {
        /// A network whose every answer is the closure's.
        pub fn new(f: impl Fn(&Request) -> Response + Send + Sync + 'static) -> MockHttp {
            MockHttp { handler: Box::new(f), seen: Mutex::new(Vec::new()), down: Default::default() }
        }

        /// How many requests were made.
        pub fn count(&self) -> usize {
            self.seen.lock().unwrap().len()
        }

        /// The addresses asked, in order.
        pub fn urls(&self) -> Vec<String> {
            self.seen.lock().unwrap().iter().map(|r| r.url.clone()).collect()
        }
    }

    impl Http for MockHttp {
        fn send(&self, ctx: &Ctx, req: &Request, max_body: usize) -> Result<Response, String> {
            if let Some(e) = ctx.err() {
                return Err(e.to_string());
            }
            self.seen.lock().unwrap().push(req.clone());
            if self.down.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("connection refused".into());
            }
            let mut r = (self.handler)(req);
            r.body.truncate(max_body);
            Ok(r)
        }
    }
}
