// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A WebSocket the test page opened, as the stream's [`WebSocket`]: what the module host gives a
//! player's browser.

use std::io;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use wittyplay_stream::connect::MAX_CLIENT_MESSAGE;
use wittyplay_stream::wsv2::{WebSocket, WsKind, WsMessage, WsRead, WsWrite};

/// An accepted WebSocket.
pub struct PageSocket(pub WebSocketStream<TcpStream>);

/// Its reading half.
pub struct PageReader(SplitStream<WebSocketStream<TcpStream>>);

/// Its writing half.
pub struct PageWriter(SplitSink<WebSocketStream<TcpStream>, Message>);

impl WebSocket for PageSocket {
    type Reader = PageReader;
    type Writer = PageWriter;

    fn split(self) -> (PageReader, PageWriter) {
        let (write, read) = self.0.split();
        (PageReader(read), PageWriter(write))
    }
}

impl WsRead for PageReader {
    async fn recv(&mut self) -> Option<WsMessage> {
        loop {
            let (kind, data) = match self.0.next().await? {
                Ok(Message::Text(t)) => (WsKind::Text, t.as_str().as_bytes().to_vec()),
                Ok(Message::Binary(b)) => (WsKind::Binary, b.to_vec()),
                Ok(Message::Close(_)) | Err(_) => return None,
                // Pings are answered by the library as it reads.
                Ok(_) => continue,
            };
            // The host lets no message through that is over what the stream takes: it closes instead.
            if data.len() > MAX_CLIENT_MESSAGE {
                return None;
            }
            return Some(WsMessage { kind, data });
        }
    }
}

impl WsWrite for PageWriter {
    async fn send(&mut self, m: WsMessage) -> io::Result<()> {
        let msg = match m.kind {
            WsKind::Text => Message::Text(String::from_utf8_lossy(&m.data).into_owned().into()),
            WsKind::Binary => Message::Binary(m.data.into()),
        };
        self.0.send(msg).await.map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e.to_string()))
    }

    async fn close(&mut self, _reason: &str, _policy_violation: bool) {
        let _ = self.0.close().await;
    }
}
