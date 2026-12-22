// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What every route uses: who is asking, how a refusal is answered, and how JSON goes out and comes
//! in. A route is written as a `do_*` function that takes the app, the host client and the person,
//! so a test can call it with a fake host ([`crate::testhost`]); the axum handler only unpacks the
//! call.

use crate::app::App;
use serde::Serialize;
use serde::de::DeserializeOwned;
use witty::web::{IntoResponse, Response, StatusCode, header};
use witty::{Cx, Problem};

/// Who is asking, as the host said with the call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    /// This module's number for them ([`App::person`]).
    pub id: i64,
    /// Its name.
    pub name: String,
    /// An administrator.
    pub admin: bool,
    /// The kind of profile: `adult`, `kids` or `guest`; empty when the account has none.
    pub profile: String,
    /// WittyPlay's own parental switches turned off for this profile (`wittyplay.<id>`).
    pub limits: Vec<String>,
    /// The profile has an age ceiling or any kind or parental switch turned off.
    pub limited: bool,
}

impl Who {
    /// The person behind a call, or 401 when nobody is signed in.
    pub fn of(app: &App, cx: &Cx) -> Result<Who, Fail> {
        Self::from_person(app, cx.person())
    }

    /// [`Who::of`], for a person the host named.
    pub fn from_person(app: &App, p: Option<&witty::module::Person>) -> Result<Who, Fail> {
        let p = p.ok_or_else(|| Fail::new(401, "PLAY401", "sign in first"))?;
        Ok(Who {
            id: app.person(&p.id)?,
            name: p.name.clone(),
            admin: p.admin,
            profile: p.profile.clone().unwrap_or_default(),
            limits: p.limits.clone(),
            limited: p.limited,
        })
    }

    /// Refuses anyone but an administrator, as Go's admin-only routes did.
    pub fn admin_only(&self) -> Result<(), Fail> {
        if self.admin { Ok(()) } else { Err(Fail::new(403, "PLAY403", "only an administrator can do that")) }
    }
}

/// A refusal or a failure, answered as a problem with the Go module's `error` field too (what the
/// views read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    /// The HTTP status.
    pub status: u16,
    /// A code for programs.
    pub code: &'static str,
    /// What to tell the person: the Go message, word for word.
    pub message: String,
}

impl Fail {
    /// A refusal with a status, a code and the words for the person.
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }

    /// 400, with Go's words.
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, "PLAY400", message)
    }

    /// 404, with Go's words.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, "PLAY404", message)
    }

    /// 503: the data folder or the server can't be reached (Go's words).
    pub fn unavailable() -> Self {
        Self::new(503, "PLAY503", "WittyPlay can't reach its data right now")
    }

    /// 500. What failed is logged, and the person is told `message`.
    pub fn failed(message: impl Into<String>, what: impl std::fmt::Display) -> Self {
        tracing::warn!(cat = "games", err = %what, "a call failed");
        Self::new(500, "PLAY500", message)
    }

    /// What the host said about a call it refused or failed: not found and not allowed are passed
    /// on as they are, anything else is a failure.
    pub fn from_host(p: &Problem) -> Self {
        match p.status {
            404 => Self::not_found("not found"),
            403 => Self::new(403, "PLAY403", "not allowed"),
            501 => Self::not_offered(p),
            _ => Self::failed("the server couldn't do that just now", p),
        }
    }

    /// 501: the server doesn't answer the call this route depends on yet. The host's own code is logged.
    pub fn not_offered(p: &Problem) -> Self {
        tracing::warn!(cat = "games", code = %p.code, "the server doesn't offer a call yet");
        Self::new(501, "PLAY501", "the server doesn't offer this yet")
    }

    /// What the host said about a call a route depends on: 501 stays 501 (the server doesn't offer it yet), not found
    /// and not allowed pass as in `from_host`, and anything else is this route's own `status`, `code` and `words`.
    pub fn host(p: &Problem, status: u16, code: &'static str, words: impl Into<String>) -> Self {
        match p.status {
            404 | 403 | 501 => Self::from_host(p),
            _ => {
                tracing::warn!(cat = "games", code = %p.code, "a call failed");
                Self::new(status, code, words)
            }
        }
    }

    /// A failure from a helper that already answered for the host: a 501 stays, anything else becomes this route's own.
    pub fn or_else_host(self, status: u16, code: &'static str, words: impl Into<String>) -> Self {
        if self.status == 501 { self } else { Self::new(status, code, words) }
    }
}

impl From<Problem> for Fail {
    fn from(p: Problem) -> Self {
        Self::from_host(&p)
    }
}

impl From<Fail> for Problem {
    fn from(f: Fail) -> Self {
        Problem::new(f.status, f.code, &f.message, "")
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "title": self.message,
            "status": self.status,
            "detail": self.message,
            "code": self.code,
            "error": self.message,
        });
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, [(header::CONTENT_TYPE, "application/problem+json"), (header::CACHE_CONTROL, "no-store")], body.to_string())
            .into_response()
    }
}

/// What a `do_*` function answers: a status and JSON, or a refusal.
pub type Done = Result<(u16, serde_json::Value), Fail>;

/// JSON that nobody keeps, as Go's writeJSON wrote it.
pub fn reply<T: Serialize>(status: u16, v: &T) -> Response {
    match serde_json::to_vec(v) {
        Ok(mut b) => {
            b.push(b'\n');
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            (status, [(header::CONTENT_TYPE, "application/json; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], b).into_response()
        }
        Err(e) => Fail::failed("the answer could not be written", e).into_response(),
    }
}

/// Turns a [`Done`] into the response.
pub fn done(d: Done) -> Response {
    match d {
        Ok((status, v)) => reply(status, &v),
        Err(f) => f.into_response(),
    }
}

/// Reads a JSON body, refusing one larger than `most` bytes (413) or one that isn't JSON (400).
pub fn body<T: DeserializeOwned>(b: &[u8], most: usize) -> Result<T, Fail> {
    if b.len() > most {
        return Err(Fail::new(413, "PLAY413", "the request is too large"));
    }
    serde_json::from_slice(b).map_err(|e| Fail::bad(format!("bad JSON: {e}")))
}

/// The first value of a query parameter.
pub fn first<'a>(q: &'a [(String, String)], name: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// A positive number from a path, as Go's pathInt: anything else is 400 with `what` named.
pub fn path_int(s: &str, what: &str) -> Result<i64, Fail> {
    match s.parse::<i64>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(Fail::bad(format!("bad {what}"))),
    }
}

#[cfg(test)]
mod fail_tests {
    use super::Fail;
    use witty::Problem;

    fn problem(status: u16) -> Problem {
        Problem::new(status, "X", "x", "")
    }

    /// A host's 501 stays 501 with WittyPlay's own code; 404 and 403 pass; anything else is the route's own answer.
    #[test]
    fn a_host_refusal_is_answered_by_its_kind() {
        let f = Fail::host(&problem(501), 502, "PLAY502", "words");
        assert_eq!((f.status, f.code), (501, "PLAY501"));
        assert_eq!(Fail::host(&problem(404), 502, "PLAY502", "words").status, 404);
        assert_eq!(Fail::host(&problem(403), 502, "PLAY502", "words").status, 403);
        for s in [400, 500, 502, 503] {
            let f = Fail::host(&problem(s), 502, "PLAY502", "words");
            assert_eq!((f.status, f.code, f.message.as_str()), (502, "PLAY502", "words"), "{s}");
        }
        assert_eq!(Fail::from_host(&problem(501)).status, 501);
        assert_eq!(Fail::from_host(&problem(500)).status, 500);
        assert_eq!(Fail::new(501, "PLAY501", "a").or_else_host(502, "PLAY502", "b").status, 501);
        assert_eq!(Fail::new(404, "PLAY404", "a").or_else_host(502, "PLAY502", "b").status, 502);
    }
}
