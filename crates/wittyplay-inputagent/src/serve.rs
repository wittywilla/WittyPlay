// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The container's end of the TCP link.

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::agent::{Agent, Error, MAX_FRAME, Sink};
use crate::{MAX_SECRET_LINE, constant_time_eq};

/// Accepts one connection at a time on `l`, checks its secret, and applies what it sends, until
/// `stop` is cancelled.
pub async fn serve(stop: &CancellationToken, l: TcpListener, secret: &str, sink: impl Fn() -> Box<dyn Sink>) -> Result<(), Error> {
    serve_with(stop, l, secret, || Agent::boxed(sink())).await
}

/// [`serve`] with an agent of the caller's making for each connection: one with a key map, or one
/// that hears bitrate requests.
pub async fn serve_with(stop: &CancellationToken, l: TcpListener, secret: &str, agent: impl Fn() -> Agent) -> Result<(), Error> {
    if secret.len() < 32 {
        return Err(Error::Message("the input agent needs a secret of 32 characters or more".into()));
    }
    loop {
        let (c, _) = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            r = l.accept() => r?,
        };
        serve_conn(stop, c, secret, agent()).await;
    }
}

/// Reads the secret's line: at most [`MAX_SECRET_LINE`] bytes, in 5 seconds.
pub(crate) async fn read_secret<R: AsyncRead + Unpin>(r: &mut BufReader<R>, secret: &str) -> bool {
    let mut line = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), async {
        let mut limited = r.take(MAX_SECRET_LINE as u64);
        limited.read_until(b'\n', &mut line).await
    })
    .await;
    match read {
        Ok(Ok(n)) if n > 0 && line.last() == Some(&b'\n') => constant_time_eq(&line[..line.len() - 1], secret.as_bytes()),
        _ => false,
    }
}

/// Reads frames until the stream ends or one is bad, handing each to the agent.
pub(crate) async fn frames<R: AsyncRead + Unpin>(stop: &CancellationToken, r: &mut BufReader<R>, agent: &mut Agent) -> std::io::Result<()> {
    let mut buf = [0u8; MAX_FRAME];
    loop {
        let n = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            n = r.read_u8() => n?,
        } as usize;
        if n == 0 || n > MAX_FRAME {
            return Err(std::io::Error::other("a bad frame"));
        }
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            r = r.read_exact(&mut buf[..n]) => { r?; }
        }
        let _ = agent.handle(&buf[..n]);
    }
}

async fn serve_conn(stop: &CancellationToken, c: tokio::net::TcpStream, secret: &str, mut agent: Agent) {
    let _ = c.set_nodelay(true);
    let mut r = BufReader::with_capacity(512, c);
    if read_secret(&mut r, secret).await {
        let _ = frames(stop, &mut r, &mut agent).await;
    }
    agent.release();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Forwarder;
    use crate::testutil::{RecordingSink, pad};
    use std::time::Instant;

    async fn wait_for(s: &RecordingSink) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let got = s.take();
            if !got.is_empty() {
                return got;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Vec::new()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn serve_needs_the_secret() {
        let secret = "s".repeat(32);
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let stop = CancellationToken::new();
        let s = RecordingSink::default();
        let (st, sc, ss) = (stop.clone(), secret.clone(), s.clone());
        let task = tokio::spawn(async move { serve(&st, l, &sc, move || Box::new(ss.clone())).await });

        let a = addr.clone();
        let wrong_secret = "x".repeat(32);
        tokio::task::spawn_blocking(move || {
            let wrong = Forwarder::new(a, wrong_secret);
            wrong.send(&pad(0, 1 << 8, 0));
            std::thread::sleep(Duration::from_millis(100));
            wrong.close();
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(s.take().is_empty(), "the wrong secret got through");

        let a = addr.clone();
        tokio::task::spawn_blocking(move || {
            let f = Forwarder::new(a, secret);
            f.send(&pad(0, 1 << 8, 0));
            std::thread::sleep(Duration::from_millis(300));
            f.close();
        });
        assert_eq!(wait_for(&s).await, ["x down"]);
        stop.cancel();
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn serve_wants_a_long_secret() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let r = serve(&CancellationToken::new(), l, "short", || Box::new(RecordingSink::default())).await;
        assert!(r.is_err());
    }

    #[test]
    fn the_forwarder_drops_what_cant_be_sent() {
        // Nothing is listening: sending never blocks for long, and never fails loudly.
        let f = Forwarder::new("127.0.0.1:1", "s".repeat(32));
        let t = Instant::now();
        f.send(&pad(0, 1, 0));
        f.send(&pad(0, 1, 0)); // inside the back-off
        f.send(&[]);
        f.send(&[0u8; 200]);
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
