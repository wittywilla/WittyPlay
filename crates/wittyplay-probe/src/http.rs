// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The least HTTP the test page needs: one request on a connection, with a body of a known length,
//! and one answer. A WebSocket upgrade is told apart by looking at the request without reading it,
//! so that the WebSocket library can take the connection over from its first byte.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The most a request's head may hold.
const MAX_HEAD: usize = 16 << 10;

/// The most a request's body may hold: a picture of the screen is the largest thing the page sends.
pub const MAX_BODY: usize = 64 << 20;

/// What was asked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// `GET`, `POST` and the like.
    pub method: String,
    /// The path, without its query.
    pub path: String,
    /// The headers, names in lower case.
    pub headers: Vec<(String, String)>,
}

impl Head {
    /// A header's value.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Whether this asks to become a WebSocket.
    pub fn is_upgrade(&self) -> bool {
        self.header("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
    }
}

/// Reads the request line and headers.
pub fn parse_head(text: &str) -> Option<Head> {
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let target = first.next()?;
    let path = target.split(['?', '#']).next().unwrap_or("").to_string();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    Some(Head { method, path, headers })
}

fn head_end(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

/// Looks at the head of what is waiting on a connection, without taking it.
pub async fn peek_head(s: &TcpStream) -> io::Result<Head> {
    let mut buf = vec![0u8; MAX_HEAD];
    let mut seen = 0;
    loop {
        s.readable().await?;
        let n = s.peek(&mut buf).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if let Some(end) = head_end(&buf[..n]) {
            return parse_head(&String::from_utf8_lossy(&buf[..end])).ok_or_else(|| io::Error::other("not a request"));
        }
        if n == buf.len() {
            return Err(io::Error::other("the request's head is too long"));
        }
        if n == seen {
            // Nothing new has come: don't spin on what is already waiting.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        seen = n;
    }
}

/// A request, read whole.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// What was asked.
    pub head: Head,
    /// What was sent with it.
    pub body: Vec<u8>,
}

/// Reads a request: its head, and a body as long as it says.
pub async fn read_request(s: &mut TcpStream) -> io::Result<Request> {
    let mut data: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 16 << 10];
    let end = loop {
        if let Some(end) = head_end(&data) {
            break end;
        }
        if data.len() > MAX_HEAD {
            return Err(io::Error::other("the request's head is too long"));
        }
        let n = s.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        data.extend_from_slice(&chunk[..n]);
    };
    let head = parse_head(&String::from_utf8_lossy(&data[..end])).ok_or_else(|| io::Error::other("not a request"))?;
    let want: usize = head.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if want > MAX_BODY {
        return Err(io::Error::other("the body is too long"));
    }
    let mut body = data[end..].to_vec();
    while body.len() < want {
        let n = s.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(want);
    Ok(Request { head, body })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Internal Server Error",
    }
}

/// The bytes of an answer.
pub fn response(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason(status),
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// Sends an answer and ends the connection.
pub async fn respond(s: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) -> io::Result<()> {
    s.write_all(&response(status, content_type, body)).await?;
    s.shutdown().await
}

/// Cuts a query value or a name as a form does: letters, digits and `-_.~` stay, a space is `+`, and
/// the rest is `%` and two capital hex digits.
fn escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Joins query pairs as Go's `url.Values.Encode` does: sorted by name, each escaped.
pub fn encode_query(pairs: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = pairs.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_head_is_read_with_its_headers_in_lower_case() {
        let h = parse_head("POST /stream?x=1 HTTP/1.1\r\nHost: a\r\nContent-Length: 12\r\nUpgrade: WebSocket\r\n\r\n").unwrap();
        assert_eq!((h.method.as_str(), h.path.as_str()), ("POST", "/stream"));
        assert_eq!(h.header("content-length"), Some("12"));
        assert!(h.is_upgrade());
        assert!(!parse_head("GET / HTTP/1.1\r\n\r\n").unwrap().is_upgrade());
        assert!(parse_head("").is_none());
    }

    #[test]
    fn an_answer_says_how_long_it_is_and_that_it_ends() {
        let r = String::from_utf8(response(404, "text/plain", b"nope")).unwrap();
        assert!(r.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(r.contains("Content-Length: 4\r\n"));
        assert!(r.contains("Connection: close\r\n"));
        assert!(r.ends_with("\r\n\r\nnope"));
    }

    #[test]
    fn the_query_is_sorted_and_escaped_as_a_form_is() {
        let pairs = vec![
            ("seconds".to_string(), "30".to_string()),
            ("label".to_string(), "a b&c".to_string()),
            ("kind".to_string(), "ws-h264".to_string()),
        ];
        assert_eq!(encode_query(&pairs), "kind=ws-h264&label=a+b%26c&seconds=30");
        assert_eq!(encode_query(&[]), "");
        assert_eq!(encode_query(&[("n".into(), "é".into())]), "n=%C3%A9");
    }

    #[tokio::test]
    async fn a_request_with_a_body_is_read_whole_and_answered() {
        use tokio::net::TcpListener;
        let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = ln.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let mut c = TcpStream::connect(addr).await.unwrap();
            c.write_all(b"POST /results HTTP/1.1\r\nContent-Length: 5\r\n\r\nhe").await.unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
            c.write_all(b"llo").await.unwrap();
            let mut got = Vec::new();
            c.read_to_end(&mut got).await.unwrap();
            String::from_utf8(got).unwrap()
        });
        let (mut s, _) = ln.accept().await.unwrap();
        let head = peek_head(&s).await.unwrap();
        assert_eq!((head.method.as_str(), head.path.as_str()), ("POST", "/results"));
        let req = read_request(&mut s).await.unwrap();
        assert_eq!(req.body, b"hello");
        respond(&mut s, 200, "text/plain", b"ok").await.unwrap();
        let said = client.await.unwrap();
        assert!(said.starts_with("HTTP/1.1 200 OK") && said.ends_with("ok"), "{said}");
    }
}
