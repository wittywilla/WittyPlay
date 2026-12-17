//! The ported Go tests. Everything here talks to fixtures: no game names, data or art from
//! anywhere real, and no network.

mod base;
mod files;
mod igdb_etc;
mod libretro;
mod logos;
mod ra;

use std::sync::Arc;

use crate::http::{Request, Response, mock::MockHttp};

pub(crate) fn mock(f: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Arc<MockHttp> {
    Arc::new(MockHttp::new(f))
}

/// The path of an address, unescaped, without its query.
pub(crate) fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let p = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
    let p = p.split('?').next().unwrap_or("");
    percent_encoding::percent_decode_str(p).decode_utf8_lossy().into_owned()
}

/// The value of one query parameter (or form field), decoded.
pub(crate) fn param(req: &Request, key: &str) -> String {
    let q = if req.method == "POST" && !req.body.is_empty() && req.header("Content-Type").starts_with("application/x-www-form-urlencoded") {
        String::from_utf8_lossy(&req.body).into_owned()
    } else {
        req.url.split_once('?').map(|x| x.1.to_string()).unwrap_or_default()
    };
    for kv in q.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            let dec = |s: &str| percent_encoding::percent_decode_str(&s.replace('+', " ")).decode_utf8_lossy().into_owned();
            if dec(k) == key {
                return dec(v);
            }
        }
    }
    String::new()
}

/// Points the archive crate at its worker program, which `cargo build -p wittyplay-archive --bins`
/// puts beside the test program. False (with a note) when it hasn't been built.
pub(crate) fn archive_worker() -> bool {
    use std::sync::OnceLock;
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let name = format!("wittyplay-archive-worker{}", std::env::consts::EXE_SUFFIX);
        let p = exe.parent().and_then(|d| d.parent()).map(|d| d.join(&name));
        match p {
            Some(p) if p.exists() => {
                wittyplay_archive::set_worker_program(p);
                true
            }
            _ => {
                eprintln!("skipped: build the archive worker first (cargo build -p wittyplay-archive --bins)");
                false
            }
        }
    })
}
