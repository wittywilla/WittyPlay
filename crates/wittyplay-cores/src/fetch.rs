// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How the crate reaches the network and the host, kept behind two small traits so tests use
//! fixtures and the module plugs in its own HTTP client and the host's `POST /v1/native/verify`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Called by a [`Fetch`] before it follows a redirect: the address it is sent to, and how many
/// requests it has made so far. An `Err` refuses the redirect, and the fetch must stop with
/// [`FetchError::Refused`] carrying that message.
pub type RedirectCheck<'a> = dyn Fn(&str, usize) -> Result<(), String> + 'a;

/// What to fetch.
pub struct FetchRequest<'a> {
    /// The address.
    pub url: &'a str,
    /// The longest the whole fetch may take, if limited.
    pub timeout: Option<Duration>,
    /// The longest the body may sit with nothing arriving, if limited. A stalled connection
    /// shouldn't hold a download open forever.
    pub idle: Option<Duration>,
    /// Asked about each redirect before it is followed.
    pub redirect: &'a RedirectCheck<'a>,
}

/// What came back.
pub struct Fetched {
    /// The HTTP status.
    pub status: u16,
    /// The address the body came from, after any redirects.
    pub final_url: String,
    /// What the server said the body would be, if it did.
    pub content_length: Option<u64>,
    /// The body. Reading it is where an idle timeout shows up.
    pub body: Box<dyn Read + Send>,
}

/// Why a fetch failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// A redirect the check refused; the message is the check's own.
    Refused(String),
    /// Anything else, in the client's words.
    Other(String),
}

/// Fetches an address. An implementation must refuse to connect to a private address (a name can
/// resolve to anything) and must ask [`FetchRequest::redirect`] before following each redirect.
/// There is deliberately no default one in this crate.
pub trait Fetch: Send + Sync {
    /// Starts a GET.
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError>;
}

/// Hands a downloaded core file to the host, which checks it and moves it into the one folder that
/// may run code (`WITTY_NATIVE`). The module calls the host's `POST /v1/native/verify {file}`.
pub trait NativeVerify: Send + Sync {
    /// Gives the file to the host; on success the host has moved it and says where it is now.
    fn verify(&self, file: &Path) -> Result<PathBuf, String>;
}

/// The status line Go printed for a status, such as `404 Not Found`.
pub(crate) fn status_line(code: u16) -> String {
    let text = match code {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        410 => "Gone",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    };
    if text.is_empty() { code.to_string() } else { format!("{code} {text}") }
}
